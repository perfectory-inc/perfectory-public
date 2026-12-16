#!/usr/bin/env python3
"""Say when AWS's ReadOnlyAccess grants a data read the CI's floor does not refuse (root ADR-0627 §3, W133).

  read_only_drift.py check     (AWS credentials that may read the policy: the alarm role; the internet)

The plan and apply roles read through AWS's managed ReadOnlyAccess under the fixed layer's floor
(infra/aws-ci-root reads.tf), which refuses the contract's ci.read_only.data_reads everywhere, objects outside the
state bucket and parameters outside the managed names. AWS changes what ReadOnlyAccess grants in two ways: a new
version of the policy, and new actions under a wildcard it already holds (`logs:Get*`). No plan checks either (that
would fail every pull request at each update, the class the change closed). This nightly check does: it reads the
live default version, expands its wildcards through AWS's service reference (servicereference.us-east-1.amazonaws.com,
every service's actions), and names every granted action that matches data_read_patterns and that neither the floor
refuses nor reviewed_not_data names. A wildcard of a service the reference does not list is named when its verb
could be one of data_read_verbs (`svc:Get*`, `svc:*`). Named actions fail the job, one `read-only-access-data-read`
annotation each and a `read-only-access-data-read-count` one, which read-only-access.yml's alert job carries to Slack
#alerts once per change (scripts/ci/ci_alert.py); adding them to data_reads or reviewed_not_data is a reviewed pull
request. A version other than the contract's with nothing named is a notice. A run that cannot read the policy or
the reference fails without those annotations: no verdict.
"""

from __future__ import annotations

import concurrent.futures
import fnmatch
import json
import subprocess
import sys
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
# The shared redaction of what a subprocess printed (orchestration/redaction/redact.py, W130).
sys.path.insert(0, str(ROOT / "platforms/foundation-platform/orchestration/redaction"))
from redact import redact  # noqa: E402

CONTRACT = ROOT / "platforms/foundation-platform/config/aws-platform.contract.json"
REFERENCE = "https://servicereference.us-east-1.amazonaws.com/"
ITEM = "read-only-access-data-read"
COUNT = "read-only-access-data-read-count"


def entries(document: dict) -> set[str]:
    return {action for statement in document["Statement"] if statement.get("Effect") == "Allow"
            for action in ([statement["Action"]] if isinstance(statement["Action"], str) else statement["Action"])}


def expand(granted: set[str], actions: dict[str, list[str]]) -> set[str]:
    """Each entry as the actions it grants, `service:Action`; an entry of a service `actions` lacks stays itself."""

    found = set()
    for entry in granted:
        service, _, pattern = entry.partition(":")
        known = actions.get(service.lower())
        if known is None:
            found.add(entry)
            continue
        found |= {f"{service.lower()}:{name}" for name in known if fnmatch.fnmatchcase(name.lower(), pattern.lower())}
    return found


def data_read(action: str, read_only: dict) -> bool:
    """Whether an action (or an unexpanded wildcard) can return data (case-insensitive, as IAM matches)."""

    verb = action.lower().partition(":")[2]
    if "*" not in verb and "?" not in verb:
        return any(fnmatch.fnmatchcase(action.lower(), pattern.lower()) for pattern in read_only["data_read_patterns"])
    prefix = verb.replace("?", "*").split("*")[0]
    return any(v.lower().startswith(prefix) or prefix.startswith(v.lower()) for v in read_only["data_read_verbs"])


def uncovered(granted: set[str], read_only: dict) -> list[str]:
    """The granted actions that can return data and that the floor neither refuses nor the review set aside."""

    known = {action.lower() for key in ("data_reads", "objects", "parameters", "reviewed_not_data")
             for action in read_only[key]}
    return sorted(action for action in granted if data_read(action, read_only) and action.lower() not in known)


def aws(*args: str) -> object:
    result = subprocess.run(["aws", "iam", *args, "--output", "json"], capture_output=True, text=True, check=False)
    if result.returncode != 0:
        raise RuntimeError(f"aws iam {args[0]}: {redact(result.stderr).strip()[-300:]}")
    return json.loads(result.stdout)


def fetch(url: str) -> object:
    with urllib.request.urlopen(url, timeout=60) as response:
        return json.load(response)


def reference(services: set[str]) -> dict[str, list[str]]:
    """Each listed service's action names, from AWS's service reference."""

    index = {each["service"]: each["url"] for each in fetch(REFERENCE)}
    wanted = sorted(service for service in services if service in index)
    with concurrent.futures.ThreadPoolExecutor(16) as pool:
        documents = pool.map(lambda service: fetch(index[service]), wanted)
        return {service: [action["Name"] for action in document["Actions"]] for service, document in zip(wanted, documents, strict=True)}


def check() -> int:
    read_only = json.loads(CONTRACT.read_text(encoding="utf-8"))["ci"]["read_only"]
    policy, pinned = read_only["policy"], read_only["version"]
    try:
        live = aws("get-policy", "--policy-arn", policy)["Policy"]["DefaultVersionId"]
        document = aws("get-policy-version", "--policy-arn", policy, "--version-id", live)["PolicyVersion"]["Document"]
        granted = entries(document)
        actions = reference({entry.partition(":")[0].lower() for entry in granted})
    except (OSError, RuntimeError, KeyError, ValueError) as error:
        print(f"read-only-drift: no verdict: {error}", file=sys.stderr)
        return 2
    found = uncovered(expand(granted, actions), read_only)
    if not found:
        if live != pinned:
            print(f"::notice title=read-only-access-version::ReadOnlyAccess is {live}, the contract {pinned}; it grants "
                  "no data read the floor misses. Bump ci.read_only.version.")
        else:
            print(f"read-only-drift: {policy} {live} grants no data read the floor misses")
        return 0
    for action in found:
        print(f"::error title={ITEM}::{action}")
    print(f"::error title={COUNT}::ReadOnlyAccess {live} (contract {pinned}) grants {len(found)} possible data read(s) "
          "the floor does not refuse: add each to ci.read_only.data_reads, or to reviewed_not_data when it is none.")
    return 1


def main(argv: list[str]) -> int:
    if argv[1:] != ["check"]:
        print(__doc__, file=sys.stderr)
        return 2
    return check()


if __name__ == "__main__":
    sys.exit(main(sys.argv))
