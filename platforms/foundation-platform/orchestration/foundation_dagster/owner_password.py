"""The owner's password's move to the AWS Zitadel (W130c, root ADR-0644 2026-12-10 addendum 2), its last step (W130d,
coordinator 2026-12-11): the gate before the move's KMS key goes.

`signed-in` runs in the one-off task infra/aws/owner-password.tf starts beside its own Zitadel. It asks that Zitadel's
event store for the owner's newest `user.human.password.check.succeeded` (Zitadel Admin API ListEvents, with the setup
task's admin token) and fails (closed) when there is none, so the step that schedules the key's deletion runs only after
the owner signed in with the moved password. It prints the event's time, never a person's name or address.
"""

import json
import re
import sys
import urllib.error
import urllib.request

from foundation_dagster.collect_lane import RunFailed

SUBJECT = re.compile(r"^[0-9]+$")
# The event Zitadel writes on the user when a password check succeeds (the Login V2 sign-in's password step).
SIGNED_IN = "user.human.password.check.succeeded"


def signed_in(zitadel_url, issuer_host, token, subject, urlopen=urllib.request.urlopen):
    """The time of the owner's newest successful password check; RunFailed when there is none. Zitadel finds its
    instance by the issuer's host, as Login V2 calls it in the service's task (CUSTOM_REQUEST_HEADERS)."""
    if not SUBJECT.match(subject):
        raise RunFailed("the identity results' owner_subject is not a Zitadel user id")
    body = json.dumps({"aggregateId": subject, "eventTypes": [SIGNED_IN], "limit": 1, "asc": False}).encode()
    request = urllib.request.Request(f"{zitadel_url}/admin/v1/events/_search", data=body, method="POST",
                                     headers={"Authorization": f"Bearer {token}", "Content-Type": "application/json",
                                              "Host": issuer_host, "X-Forwarded-Proto": "https"})
    try:
        with urlopen(request, timeout=30) as response:
            events = json.loads(response.read()).get("events") or []
    except urllib.error.HTTPError as error:
        raise RunFailed(f"Zitadel refused the event search: HTTP {error.code}") from None
    found = [event for event in events if (event.get("type") or {}).get("type") == SIGNED_IN]
    if not found:
        raise RunFailed(f"the owner has no {SIGNED_IN} on the AWS Zitadel: not signed in yet; the key stays")
    return found[0].get("creationDate", "")


if __name__ == "__main__":
    import os

    if sys.argv[1:] != ["signed-in"]:
        sys.exit(f"usage: {sys.argv[0]} signed-in")
    _at = signed_in(os.environ["ZITADEL_URL"], os.environ["ISSUER_HOST"], os.environ["ADMIN_TOKEN"], os.environ["OWNER_SUBJECT"])
    print(f"owner password: the owner signed in on the AWS Zitadel (newest password check {_at})")
