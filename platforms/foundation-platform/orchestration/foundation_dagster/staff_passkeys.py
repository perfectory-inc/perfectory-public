"""Staff sign in with a passkey, not a password (contract identity.staff_passkeys): the one way for everyone.

Runs in the one-off task infra/aws/staff-passkeys.tf starts beside its own Zitadel, once per value of the contract's
`run`. For every active person of the staff organization but the break-glass account:

- fewer than PASSKEYS passkeys: a registration link for each one missing goes to their mail address, so a new employee
  and one who lost their devices (their old passkeys deleted first) take the same way;
- PASSKEYS or more, each used for a sign-in of its own, and a password still set: the password becomes a random value
  nobody has (Zitadel has no call that removes one);
- otherwise nothing: they still sign in as before, and the next run asks again.

`count-failures` only reads: the wrong passwords of each staff account and of everyone else, by day.

Both print counts, never a name, an address, a link or a password.
"""

import collections
import datetime
import json
import re
import secrets
import sys
import time
import urllib.error
import urllib.request

from foundation_dagster.collect_lane import RunFailed

# Two devices, so that losing one locks nobody out.
PASSKEYS = 2
# Login V2 signs a person in with the new passkey as it registers it: the second sign-in is the first of its own.
SIGN_INS = 2
PAGE = 1000
MAIL_SECONDS = 180
SUBJECT = re.compile(r"^[0-9]+$")
WRONG_PASSWORD = "user.human.password.check.failed"
RIGHT_PASSWORD = "user.human.password.check.succeeded"
KST = datetime.timezone(datetime.timedelta(hours=9))
MAILED = "user.human.passwordless.initialization.code.sent"
# Zitadel writes it on the sign-in's session, with the passkey's id, each time a passkey signs someone in
# (internal/command/session.go WebAuthNChecked).
USED = "user.human.passwordless.token.signcount.changed"
# Zitadel's default link opens its old login page while the instance does not force Login V2, so the link is named.
LINK = "/ui/v2/login/passkey/set?userId={{.UserID}}&code={{.Code}}&codeId={{.CodeID}}&organization={{.OrgID}}"


class Zitadel:
    """The admin token's calls. Zitadel finds its instance by the issuer's host, as privacy.py calls it."""

    def __init__(self, url, issuer_host, token, urlopen=urllib.request.urlopen):
        self.url, self.issuer_host, self.urlopen = url, issuer_host, urlopen
        self.headers = {"Authorization": f"Bearer {token}", "Host": issuer_host, "X-Forwarded-Proto": "https",
                        "Content-Type": "application/json"}

    def call(self, what, method, path, body=None):
        request = urllib.request.Request(f"{self.url}{path}", method=method, headers=self.headers,
                                         data=None if body is None else json.dumps(body).encode())
        try:
            with self.urlopen(request, timeout=30) as response:
                return json.loads(response.read() or b"{}")
        except urllib.error.HTTPError as error:
            raise RunFailed(f"Zitadel refused {what}: HTTP {error.code}") from None

    def people(self, *queries):
        """The people of the admin token's own organization, the staff's."""
        org = self.call("the organization", "GET", "/management/v1/orgs/me")["org"]["id"]
        return self.call("the staff's list", "POST", "/v2/users", {
            "query": {"limit": PAGE},
            "queries": [{"organizationIdQuery": {"organizationId": org}}, {"typeQuery": {"type": "TYPE_HUMAN"}}, *queries],
        }).get("result") or []

    def staff(self, break_glass):
        """Its active people but the break-glass account."""
        found = self.people({"stateQuery": {"state": "USER_STATE_ACTIVE"}})
        if len(found) >= PAGE or not any(user["username"] == break_glass for user in found):
            raise RunFailed("the staff's list is cut short or holds no break-glass account; nothing was changed")
        people = [user["userId"] for user in found if user["username"] != break_glass]
        if not all(SUBJECT.match(person) for person in people):
            raise RunFailed("the staff's list holds an id that is not a Zitadel user id; nothing was changed")
        return people

    def events(self, kind, aggregate_type, **more):
        return self.call("the events", "POST", "/admin/v1/events/_search",
                         {"eventTypes": [kind], "aggregateTypes": [aggregate_type], "limit": PAGE, "asc": False, **more}
                         ).get("events") or []

    def used_passkeys(self):
        # shortcut: the newest PAGE passkey sign-ins of the instance; an older one counts as not used, so the password
        # stays and new sign-ins settle it. Page through them when members use passkeys.
        return collections.Counter((event.get("payload") or {}).get("webAuthNTokenId")
                                   for event in self.events(USED, "session"))

    def passkeys(self, person):
        return {key["id"] for key in self.call("a person's passkeys", "POST", f"/v2/users/{person}/passkeys/_search",
                                               {}).get("result") or [] if key.get("state") == "AUTH_FACTOR_STATE_READY"}

    def has_password(self, person):
        methods = self.call("a person's sign-in methods", "GET", f"/v2/users/{person}/authentication_methods")
        return "AUTHENTICATION_METHOD_TYPE_PASSWORD" in (methods.get("authMethodTypes") or [])

    def send_link(self, person):
        self.call("a registration link", "POST", f"/v2/users/{person}/passkeys/registration_link",
                  {"sendLink": {"urlTemplate": f"https://{self.issuer_host}{LINK}"}})

    def forget_password(self, person):
        # Upper and lower case, a digit and a sign for any complexity policy, under bcrypt's 72 bytes.
        self.call("a new password", "POST", f"/v2/users/{person}/password",
                  {"newPassword": {"password": secrets.token_urlsafe(48) + "aA1!", "changeRequired": False}})

    def mailed(self, person):
        return len(self.events(MAILED, "user", aggregateId=person))


def run(zitadel, break_glass, sleep=time.sleep):
    people, used = zitadel.staff(break_glass), zitadel.used_passkeys()
    links, forgotten, waiting, settled = {}, 0, 0, 0
    for person in people:
        keys = zitadel.passkeys(person)
        if len(keys) < PASSKEYS:
            before = zitadel.mailed(person)
            for _ in range(PASSKEYS - len(keys)):
                zitadel.send_link(person)
            links[person] = before + PASSKEYS - len(keys)
        elif not zitadel.has_password(person):
            settled += 1
        elif all(used[key] >= SIGN_INS for key in keys):
            zitadel.forget_password(person)
            forgotten += 1
        else:
            waiting += 1
    print(f"staff passkeys: {len(people)} people; {len(links)} sent a link for each passkey missing, {forgotten} "
          f"passwords made random, {waiting} still to sign in once with each passkey, {settled} already without a "
          "password", flush=True)
    # This task's Zitadel may be the one that sends the mail, so it stays until every link has gone out.
    for _ in range(MAIL_SECONDS // 5):
        links = {person: sent for person, sent in links.items() if zitadel.mailed(person) < sent}
        if not links:
            return
        sleep(5)
    raise RunFailed(f"the links of {len(links)} people were not mailed in {MAIL_SECONDS} seconds")


def count_failures(zitadel, break_glass):
    """Wrong passwords, beside right ones, by account and Korean day: staff by the order they were made, the rest as one."""
    staff = sorted(zitadel.people(), key=lambda user: user["details"]["creationDate"])
    label = {user["userId"]: "break-glass" if user["username"] == break_glass else f"staff {number}"
             for number, user in enumerate(staff, 1)}
    counts, accounts = collections.defaultdict(collections.Counter), collections.defaultdict(set)
    for kind in (WRONG_PASSWORD, RIGHT_PASSWORD):
        events = zitadel.events(kind, "user")
        if len(events) == PAGE:
            print(f"staff passkeys: only the newest {PAGE} {kind}, since {events[-1]['creationDate']}", flush=True)
        for event in events:
            who = event["aggregate"]["id"]
            at = datetime.datetime.fromisoformat(event["creationDate"].replace("Z", "+00:00")).astimezone(KST)
            row = (at.date().isoformat(), label.get(who, "not staff"))
            counts[row][kind] += 1
            accounts[row].add(who)
    for (day, who), count in sorted(counts.items()):
        print(f"staff passkeys: {day} {who}: {count[WRONG_PASSWORD]} wrong, {count[RIGHT_PASSWORD]} right, "
              f"{len(accounts[day, who])} accounts", flush=True)
    organizations = zitadel.call("the organizations", "POST", "/v2/organizations/_search", {}).get("result") or []
    print(f"staff passkeys: {len(staff)} staff accounts, {len(organizations)} organizations", flush=True)


if __name__ == "__main__":
    import os

    command = {"run": run, "count-failures": count_failures}.get(" ".join(sys.argv[1:]))
    if command is None:
        sys.exit(f"usage: {sys.argv[0]} run|count-failures")
    command(Zitadel(os.environ["ZITADEL_URL"], os.environ["ISSUER_HOST"], os.environ["ADMIN_TOKEN"]),
            os.environ["BREAK_GLASS_USERNAME"])
