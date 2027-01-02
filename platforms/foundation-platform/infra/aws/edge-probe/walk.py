"""The ways a person comes in, walked with reads alone and by the addresses they use: looking around (the map, its tile, a
search, a parcel, a listing and its photo), a member's sign-in up to the page that asks for the password, and the staff
door up to its login page. The edge probe walks them every few minutes (handler.py), and e2e/run.sh walks them over the
images a release ships, so what to open, and what says that it opened, is written here alone:

    python walk.py <issuer host> <{app: {client_id, redirect_uri, login}}> <API host> [<path of the tiles' manifest>]

Not e2e's own steps: they need a browser, which would be an image for this one Lambda. So a screen that is served whole
and then breaks in the browser is not seen here."""

from __future__ import annotations

import html
import json
import math
import re
import sys
import time
import urllib.error
import urllib.parse
import urllib.request
from html.parser import HTMLParser

# RFC 7636's example challenge: a public client must send one, and the walk stops at the login page, so no code is ever
# redeemed.
PKCE_CHALLENGE = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
MAX_REDIRECTS = 5
CODE = re.compile(r'"(/_next/static/[^"]+\.js)"')
REDIRECTS = (301, 302, 303, 307, 308)
TILE_ZOOM = 16
# The smallest display size of a listing's photo (config/r2-connections.contract.json parcel_media): its original is not served.
PHOTO = "/media/sized/width=400,fit=scale-down,format=webp,metadata=none/"
# Cloudflare Access, the door before every staff app: its own callback is no app to open.
ACCESS = ".cloudflareaccess.com"
JOURNEYS = ("browse", "sign_in", "staff")


class _NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, *args, **kwargs):
        return None


def getter(within: float, opener=None):
    """GET one address (POST with `form`), no redirect followed: (its status, or None with why, where it sends to, its
    body)."""
    opener = opener or urllib.request.build_opener(_NoRedirect)

    def get(url: str, form: bytes | None = None) -> tuple[int | None, str | None, str]:
        # The site takes a form only from a page of its own, which a browser says by this header.
        of_its_own = {"Sec-Fetch-Site": "same-origin"} if form is not None else {}
        request = urllib.request.Request(url, form, headers={"User-Agent": "perfectory-edge-probe", **of_its_own})
        try:
            with opener.open(request, timeout=within) as response:
                return response.status, response.headers.get("Location"), response.read().decode(errors="replace")
        except urllib.error.HTTPError as error:
            return error.code, error.headers.get("Location"), ""
        except (urllib.error.URLError, TimeoutError, OSError) as error:
            return None, None, str(error)

    return get


class _Screen(HTMLParser):
    """A page but for its scripts: the words of every screen travel in them, so only what is outside them is on this one."""

    def __init__(self, page: str):
        super().__init__()
        self.shown: list[str] = []
        self.in_script = False
        self.feed(page)
        self.close()

    def handle_starttag(self, tag, attrs):
        self.in_script = tag == "script"
        if not self.in_script:
            self.shown.append(self.get_starttag_text())

    def handle_endtag(self, tag):
        if not self.in_script:
            self.shown.append(f"</{tag}>")
        self.in_script = False

    def handle_data(self, data):
        if not self.in_script:
            self.shown.append(data)


def opened(get, url: str, shows: str) -> tuple[str | None, str]:
    """`url` opened as a browser opens it, its redirects followed on its own host: (why it is not a page of 200 with
    `shows` on it, None when it is; the page)."""
    host = urllib.parse.urlsplit(url).hostname
    status, location, body = get(url)
    for _ in range(MAX_REDIRECTS):
        there = urllib.parse.urljoin(url, location or "")
        if status not in REDIRECTS or urllib.parse.urlsplit(there).hostname != host:
            break
        url = there
        status, location, body = get(url)
    # Without the sign-in's request, which is that person's alone.
    said = f"GET {url.split('?authRequest=')[0]} answered"
    if status != 200:
        return f"{said} {status or body}, not 200", body
    # A photo and a script's file open here too, and are no page to read.
    return (None if not shows or shows in "".join(_Screen(body).shown) else f"{said} 200 without {shows!r}"), body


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
    failures = login_page(issuer, authorize, get, site)
    elapsed = clock() - started
    return failures or ([f"the login page took {elapsed:.1f} s, over {within:g} s"] if elapsed > within else [])


def login_page(issuer: str, authorize: str, get, site: str | None = None) -> list[str]:
    """`authorize` into the login page it sends a browser to: the member site's own, or the issuer's."""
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
    return [failure] if failure else []


def staff_door(issuer: str, app: dict, get) -> list[str]:
    """A staff app opened at its own address: the page before it must hold the button of the issuer's sign-in, and the
    button must reach the login page."""
    url = urllib.parse.urljoin(app["redirect_uri"], "/")
    status, location, page = get(url)
    if status in REDIRECTS and location:
        url = urllib.parse.urljoin(url, location)
        status, _, page = get(url)
    button = re.search(rf'href="(https://{re.escape(issuer)}/oauth/v2/authorize\?[^"]+)"', page)
    if status != 200 or not button:
        return [f"GET {url.partition('?')[0]} answered {status or page} without the button of the issuer's sign-in"]
    return login_page(issuer, html.unescape(button[1]), get)


def tile_at(lat: float, lon: float, zoom: int) -> str:
    across = 2**zoom
    y = (1 - math.asinh(math.tan(math.radians(lat))) / math.pi) / 2
    return f"{zoom}/{int((lon + 180) / 360 * across)}/{int(y * across)}"


def land(api: str, manifest: str, address: str, get) -> list[str]:
    """The parcel a search for `address` finds: its place, its document, and the map's tile that must hold it."""
    said = ""

    def read(path: str) -> str:
        nonlocal said
        said = f"GET https://{api}{path} answered"
        status, _, body = get(f"https://{api}{path}")
        if status != 200:
            raise LookupError(f"{status or body}, not 200")
        return body

    try:
        tiles = json.loads(read(manifest))["publication_units"]["parcels"]["source"]["tiles_url_template"]
        lots = json.loads(read(f"/v1/search?q={urllib.parse.quote(address)}"))["lots"]
        if not lots:
            raise LookupError("200 without a lot")
        place = json.loads(read(f"/v1/places/{lots[0]['place_id']}"))
        read(f"/v1/parcels/by-pnu/{place['current_code']}")
        tile = read(urllib.parse.urlsplit(tiles).path.replace("{z}/{x}/{y}", tile_at(place["lat"], place["lon"], TILE_ZOOM)))
        # A map drawn before a town's code changed holds the number the parcel had.
        if not any(number and number in tile for number in (place["current_code"], *(was["code"] for was in place["history"]))):
            raise LookupError("200 without the parcel on it")
    except KeyError as error:
        return [f"{said} 200 without {error}"]
    except (LookupError, ValueError) as error:
        return [f"{said} {error}"]
    return []


def browse(site: str, api: str, manifest: str | None, get) -> list[str]:
    """The first screen and the code it runs, then the listing the list says first, its parcel and a photo. Their
    failures. Without `manifest` nothing is asked of the map's data and the photos, which a stack of e2e does not have."""
    first, page = opened(get, f"{site}/", "매물")
    failures = [first]
    if code := CODE.search(page):
        failures.append(opened(get, f"{site}{code[1]}", "")[0])
    elif not first:
        failures.append(f"GET {site}/ answered 200 without the code it runs")
    listings = f"https://{api}/v1/listings"
    status, _, body = get(listings)
    try:
        items = json.loads(body)["items"] if status == 200 else []
    except (ValueError, LookupError):
        items = []
    if not items:
        failures.append(f"GET {listings} answered {status or body} with no listing to open")
    else:
        listing = items[0]["listing"]
        if manifest:
            failures.extend(land(api, manifest, items[0].get("address") or "", get))
            photo = next((key for item in items for key in item["listing"].get("photos") or () if "/listing-photo/" in key), None)
            failures.append(opened(get, f"https://{api}{PHOTO}{photo}", "")[0] if photo else None)
        # The server reads the listing for the page's name: the page of one it could not read has the site's.
        failures.append(opened(get, f"{site}/listings/{listing['listing_id']}", " — 공짱</title>")[0])
        # The browser reads the parcel: here only that its address opens the map.
        failures.append(opened(get, f"{site}/listings?p=parcel:{listing['parcels'][0]['pnu']}.summary", "매물")[0])
    return [failure for failure in failures if failure]


def walk(issuer: str, apps: dict[str, dict], api: str, within: float, manifest: str | None = None) -> dict[str, list[str]]:
    """{the way in: its failures, each named by its app} of every web app (`apps`, identity-zitadel output sign_in_probe:
    name -> client id, redirect and login page). A way in no app of `apps` has is left out."""
    get, found = getter(within), {}
    for name, app in sorted(apps.items()):
        ways = {}
        if site := member_site(issuer, app):
            ways["sign_in"] = sign_in(issuer, app, within)
            ways["browse"] = browse(site, api, manifest, get)
        else:
            ways["staff"] = sign_in(issuer, app, within)
            if not urllib.parse.urlsplit(app["redirect_uri"]).hostname.endswith(ACCESS):
                ways["staff"] += staff_door(issuer, app, get)
        for way, failures in ways.items():
            found.setdefault(way, []).extend(f"{name}: {failure}" for failure in failures)
    return found


if __name__ == "__main__":
    walked = walk(sys.argv[1], json.loads(sys.argv[2]), sys.argv[3], 30, *sys.argv[4:])
    for way, broken in walked.items():
        print(way, "\n  ".join(["failed:", *broken] if broken else ["opened"]))
    sys.exit(1 if any(walked.values()) or not walked else 0)
