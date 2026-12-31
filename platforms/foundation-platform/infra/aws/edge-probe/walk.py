"""What a person opens, walked with reads alone: every web app's sign-in up to its login page, then a member site's
screens as someone who never signed in. The edge probe walks it every few minutes (handler.py), and e2e/run.sh walks it
over the images a release ships, so what to open, and what says that it opened, is written here alone:

    python walk.py <issuer host> <{app: {client_id, redirect_uri, login}}> <API host>

Not e2e's own steps: they need a browser, which would be an image for this one Lambda. So a screen that is served whole
and then breaks in the browser is not seen here."""

from __future__ import annotations

import json
import re
import sys
import time
import urllib.error
import urllib.parse
import urllib.request

# RFC 7636's example challenge: a public client must send one, and the walk stops at the login page, so no code is ever
# redeemed.
PKCE_CHALLENGE = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
MAX_REDIRECTS = 5
# The words of every screen travel in its scripts: only what is outside them is on the screen.
SCRIPT = re.compile(r"<script\b.*?</script>", re.DOTALL)
CODE = re.compile(r'"(/_next/static/[^"]+\.js)"')


class _NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, *args, **kwargs):
        return None


def getter(within: float, opener=None):
    """GET one address (POST with `form`), no redirect followed: (its status, or None with why, where it sends to, its
    body)."""
    opener = opener or urllib.request.build_opener(_NoRedirect)

    def get(url: str, form: bytes | None = None) -> tuple[int | None, str | None, str]:
        request = urllib.request.Request(url, form, headers={"User-Agent": "perfectory-edge-probe"})
        try:
            with opener.open(request, timeout=within) as response:
                return response.status, response.headers.get("Location"), response.read().decode(errors="replace")
        except urllib.error.HTTPError as error:
            return error.code, error.headers.get("Location"), ""
        except (urllib.error.URLError, TimeoutError, OSError) as error:
            return None, None, str(error)

    return get


def opened(get, url: str, shows: str) -> tuple[str | None, str]:
    """`url` opened as a browser opens it, its redirects followed on its own host: (why it is not a page of 200 with
    `shows` on it, None when it is; the page)."""
    host = urllib.parse.urlsplit(url).hostname
    status, location, body = get(url)
    for _ in range(MAX_REDIRECTS):
        there = urllib.parse.urljoin(url, location or "")
        if status not in (301, 302, 303, 307, 308) or urllib.parse.urlsplit(there).hostname != host:
            break
        url = there
        status, location, body = get(url)
    # Without the sign-in's request, which is that person's alone.
    said = f"GET {url.split('?authRequest=')[0]} answered"
    if status != 200:
        return f"{said} {status or body}, not 200", body
    return (None if shows in SCRIPT.sub("", body) else f"{said} 200 without {shows!r}"), body


def member_site(issuer: str, app: dict) -> str | None:
    """The site a member app signs in on, by its own pages (its login_version's base URI); None: on the issuer's."""
    login = app.get("login") or ""
    return login if login and urllib.parse.urlsplit(login).hostname != issuer else None


def sign_in(issuer: str, app: dict, within: float, opener=None, clock=time.monotonic) -> list[str]:
    """The sign-in as a browser starts it: the issuer's authorize for `app` must redirect into its login page (an
    authRequest), that page must open, and all within `within` seconds. Its failures (none: it signed in)."""
    get = getter(within, opener)
    site = member_site(issuer, app)
    query = urllib.parse.urlencode({"response_type": "code", "scope": "openid", "client_id": app.get("client_id", ""),
                                    "redirect_uri": app.get("redirect_uri", ""), "code_challenge": PKCE_CHALLENGE,
                                    "code_challenge_method": "S256"})
    authorize = f"https://{issuer}/oauth/v2/authorize?{query}"
    started = clock()
    if site:
        # The product's own button: its request names the members' organization, and the members' API refuses one that
        # does not.
        button = f"{site}/api/auth/login"
        status, location, _ = get(button, b"returnTo=/")
        if status not in (302, 303) or not (location or "").startswith(f"https://{issuer}/oauth/v2/authorize?"):
            return [f"POST {button} answered {status}, not a redirect to the issuer's authorize"]
        authorize = location
    status, location, _ = get(authorize)
    if status not in (302, 303) or "authRequest=" not in (location or ""):
        return [f"authorize answered {status}, not a redirect into the login page"]
    login = urllib.parse.urljoin(authorize, location)
    if site and not login.startswith(f"{site}/login?"):
        return [f"authorize sent the browser to {login.split('?')[0]}, not {site}/login"]
    if not site and urllib.parse.urlsplit(login).hostname != issuer:
        return ["authorize redirected off the issuer"]
    # The product's page asks for the password only when the members' API takes the request; when not, it says so in a
    # page of 200.
    failure, _ = opened(get, login, 'name="password"' if site else "")
    if failure:
        return [failure]
    elapsed = clock() - started
    return [f"the login page took {elapsed:.1f} s, over {within:g} s"] if elapsed > within else []


def screens(site: str, api: str, get) -> list[str]:
    """The first screen and the code it runs, a public listing and its parcel. Their failures."""
    first, page = opened(get, f"{site}/", "매물")
    failures = [first]
    if code := CODE.search(page):
        failures.append(opened(get, f"{site}{code[1]}", "")[0])
    elif not first:
        failures.append(f"GET {site}/ answered 200 without the code it runs")
    listings = f"https://{api}/v1/listings?limit=1"
    status, _, body = get(listings)
    try:
        listing = json.loads(body)["items"][0]["listing"] if status == 200 else None
    except (ValueError, LookupError):
        listing = None
    if listing is None:
        failures.append(f"GET {listings} answered {status or body} with no listing to open")
    else:
        # The server reads the listing for the page's name: the page of one it could not read has the site's.
        failures.append(opened(get, f"{site}/listings/{listing['listing_id']}", " — 공짱</title>")[0])
        # The browser reads the parcel: here only that its address opens the map.
        failures.append(opened(get, f"{site}/listings?p=parcel:{listing['parcels'][0]['pnu']}.summary", "매물")[0])
    return [failure for failure in failures if failure]


def walk(issuer: str, apps: dict[str, dict], api: str, within: float, sign_in=sign_in, screens=screens) -> list[str]:
    """Every web app's sign-in (`apps`, identity-zitadel output sign_in_probe: name -> client id, redirect and login
    page) and every member site's screens, each failure named by its app; none to walk is a failure, as the parameter
    before the identity configuration wrote it."""
    if not apps:
        return ["no web app to walk: the identity configuration has not written the parameter"]
    failures = []
    for name, app in sorted(apps.items()):
        found = sign_in(issuer, app, within)
        if site := member_site(issuer, app):
            found = found + screens(site, api, getter(within))
        failures.extend(f"{name}: {failure}" for failure in found)
    return failures


if __name__ == "__main__":
    broken = walk(sys.argv[1], json.loads(sys.argv[2]), sys.argv[3], within=30)
    print("\n".join(broken) or "every screen opened")
    sys.exit(1 if broken else 0)
