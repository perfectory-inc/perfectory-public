"""How often a wrong password was tried, by account and Korean day (coordinator 2026-12-22): the login page took any
number of tries until that day. It only reads.

Runs once in the task infra/aws/password-failures.tf starts beside its own Zitadel. It prints counts, never a name, an
address or an id. The task, its stack file and this module go once it has run.
"""

import collections
import datetime
import json
import urllib.request

PAGE = 1000
KST = datetime.timezone(datetime.timedelta(hours=9))
# The mails beside the passwords: which staff links were sent while they opened the old login page.
KINDS = {"user.human.password.check.failed": "wrong", "user.human.password.check.succeeded": "right",
         "user.human.invite.code.sent": "invitations", "user.human.password.code.sent": "reset mails"}


def count(url, issuer_host, token, break_glass, urlopen=urllib.request.urlopen):
    def call(path, sent=None):
        # Zitadel finds its instance by the issuer's host.
        request = urllib.request.Request(f"{url}{path}", method="POST" if sent is not None else "GET",
                                         data=None if sent is None else json.dumps(sent).encode(), headers={
            "Authorization": f"Bearer {token}", "Host": issuer_host, "X-Forwarded-Proto": "https", "Content-Type": "application/json"})
        with urlopen(request, timeout=30) as response:
            return json.loads(response.read())

    org = call("/management/v1/orgs/me")["org"]["id"]
    staff = sorted(call("/v2/users", {"query": {"limit": PAGE}, "queries": [
        {"organizationIdQuery": {"organizationId": org}}, {"typeQuery": {"type": "TYPE_HUMAN"}}]}).get("result") or [],
        key=lambda user: user["details"]["creationDate"])
    label = {user["userId"]: "break-glass" if user["username"] == break_glass else f"staff {number}"
             for number, user in enumerate(staff, 1)}
    counts, accounts = collections.defaultdict(collections.Counter), collections.defaultdict(set)
    for kind, name in KINDS.items():
        events = call("/admin/v1/events/_search", {"eventTypes": [kind], "aggregateTypes": ["user"], "limit": PAGE,
                                                    "asc": False}).get("events") or []
        if len(events) == PAGE:
            print(f"password failures: only the newest {PAGE} {name}, since {events[-1]['creationDate']}", flush=True)
        for event in events:
            who = event["aggregate"]["id"]
            at = datetime.datetime.fromisoformat(event["creationDate"].replace("Z", "+00:00")).astimezone(KST)
            row = (at.date().isoformat(), label.get(who, "not staff"))
            counts[row][name] += 1
            accounts[row].add(who)
    for (day, who), found in sorted(counts.items()):
        print(f"password failures: {day} {who}: " + ", ".join(f"{found[name]} {name}" for name in KINDS.values())
              + f", {len(accounts[day, who])} accounts", flush=True)
    print(f"password failures: {len(staff)} staff accounts", flush=True)


if __name__ == "__main__":
    import os

    count(os.environ["ZITADEL_URL"], os.environ["ISSUER_HOST"], os.environ["ADMIN_TOKEN"], os.environ["BREAK_GLASS_USERNAME"])
