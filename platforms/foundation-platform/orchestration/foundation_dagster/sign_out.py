#!/usr/bin/env python3
"""Sign everyone of an organization out at once: the task of the word `sign_out` (infra/say; infra/aws says.tf).

    sign_out.py staff | members

An organization that was off for a moment refuses every refresh token from before, for good (Zitadel v4.23.2
internal/command/org_auth.go), and its sign-in page finds none of its sessions again (internal/query/projection/
session.go), so a cookie opens nothing; an access token lives minutes. Passwords and accounts stay. Whatever happens in
between, also a task told to stop, the organization is turned on again; saying the word once more turns on one that a
killed task left off.
"""

from __future__ import annotations

import json
import os
import pathlib
import signal
import sys
import time
import urllib.error
import urllib.request
from collections.abc import Callable

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[1]))
from foundation_dagster import zitadel  # noqa: E402

CONTRACT = json.loads((pathlib.Path(__file__).resolve().parents[2] / "config" / "aws-platform.contract.json").read_text(encoding="utf-8"))
ORGANIZATIONS = {"staff": CONTRACT["identity"]["zitadel"]["org"], "members": CONTRACT["identity"]["zitadel"]["member_org"]}
# What Zitadel answers of an organization that is already so (internal/command/org.go).
ALREADY = {"deactivate": "EVENT-Dbs2g", "activate": "EVENT-bfnrh"}
TRIES, PAUSE = 10, 3


def organization(call: Callable[..., dict], name: str) -> str:
    found = call("POST", "/v2/organizations/_search", {"queries": [{"nameQuery": {"name": name, "method": "TEXT_QUERY_METHOD_EQUALS"}}]}).get("result", [])
    if len(found) != 1:
        sys.exit(f"sign-out: {len(found)} organizations are named {name}")
    # A user of an organization that is off is refused, so this one could not turn its own on again.
    if call("GET", "/auth/v1/users/me")["user"]["details"]["resourceOwner"] == found[0]["id"]:
        sys.exit(f"sign-out: this task signs in as one of {name}")
    return found[0]["id"]


def switch(call: Callable[..., dict], organization_id: str, to: str, sleep: Callable[[float], None] = time.sleep) -> None:
    for left in reversed(range(TRIES)):
        try:
            call("POST", f"/v2/organizations/{organization_id}/{to}", {})
            return
        except urllib.error.HTTPError as refused:
            said = refused.read().decode("utf-8", "replace")
            if ALREADY[to] in said:
                return
            said = f"HTTP {refused.code} {said}"
        except OSError as unheard:
            said = str(unheard)
        if left:
            sleep(PAUSE)
    sys.exit(f"sign-out: {to} failed: {said}")


def sign_out(call: Callable[..., dict], who: str, sleep: Callable[[float], None] = time.sleep) -> None:
    organization_id = organization(call, ORGANIZATIONS[who])
    try:
        switch(call, organization_id, "deactivate", sleep)
    finally:
        switch(call, organization_id, "activate", sleep)
    print(f"sign-out: everyone of {who} is signed out", flush=True)


def main() -> None:
    [who] = sys.argv[1:]
    # ECS stops a task with SIGTERM: an exit, which turns the organization on again, and a second one is not heard.
    def stopped(*_: object) -> None:
        signal.signal(signal.SIGTERM, signal.SIG_IGN)
        sys.exit("sign-out: told to stop")

    signal.signal(signal.SIGTERM, stopped)
    sign_out(zitadel.caller(os.environ["ZITADEL_URL"], os.environ["ISSUER_HOST"], os.environ["ADMIN_TOKEN"]), who)


if __name__ == "__main__":
    main()
