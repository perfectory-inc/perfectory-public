#!/usr/bin/env python3
"""Say when AWS's ReadOnlyAccess grows a data read the CI's floor does not refuse (root ADR-0627 §3, W133).

  read_only_drift.py check     (AWS credentials that may read the policy: the alarm role)

The plan and apply roles read through AWS's managed ReadOnlyAccess under the fixed layer's floor
(infra/aws-ci-root reads.tf), which refuses the calls the contract's ci.read_only names: data_reads, and objects
and parameters outside the stacks' own. AWS updates ReadOnlyAccess often, so no plan checks its version (that would
fail every pull request at each update, the class the change closed). This nightly check does: it reads the live
default version and the contract's, and for every entry the live one adds asks whether it can grant a call the
floor does not refuse that returns data: an exact action matching data_read_patterns, or a wildcard entry
(`svc:Get*`, `svc:*`) whose verb could be one of data_read_verbs, so a new service's `Get*` is named and its
`Describe*` and `List*` are not. The floor covers exact actions only. Such entries fail the job, one `read-only-access-data-read` annotation each and a
`read-only-access-data-read-count` one, which aws-plan.yml's alert job carries to Slack #alerts once per change
(scripts/ci/ci_alert.py). A new version that adds none is a notice: bumping the contract's version (and data_reads)
stays a reviewed pull request. A run that cannot read the policy fails without those annotations: no verdict.
"""

from __future__ import annotations

import fnmatch
import json
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
CONTRACT = ROOT / "platforms/foundation-platform/config/aws-platform.contract.json"
ITEM = "read-only-access-data-read"
COUNT = "read-only-access-data-read-count"


def data_read(entry: str, read_only: dict) -> bool:
    """Whether an entry of ReadOnlyAccess can grant a call returning data (case-insensitive, as IAM matches)."""

    service, _, action = entry.lower().partition(":")
    if "*" not in action and "?" not in action:
        return any(fnmatch.fnmatchcase(entry.lower(), pattern.lower()) for pattern in read_only["data_read_patterns"])
    prefix = action.replace("?", "*").split("*")[0]
    return any(verb.lower().startswith(prefix) or prefix.startswith(verb.lower()) for verb in read_only["data_read_verbs"])


def entries(document: dict) -> set[str]:
    return {action for statement in document["Statement"] if statement.get("Effect") == "Allow"
            for action in ([statement["Action"]] if isinstance(statement["Action"], str) else statement["Action"])}


def uncovered(added: set[str], read_only: dict) -> list[str]:
    """The added entries that can grant a data read the floor does not refuse."""

    floor = {action.lower() for action in read_only["data_reads"] + read_only["objects"] + read_only["parameters"]}
    return sorted(entry for entry in added
                  if data_read(entry, read_only) and entry.lower() not in floor)


def aws(*args: str) -> object:
    result = subprocess.run(["aws", "iam", *args, "--output", "json"], capture_output=True, text=True, check=False)
    if result.returncode != 0:
        raise RuntimeError(f"aws iam {args[0]}: {result.stderr.strip()[-300:]}")
    return json.loads(result.stdout)


def document(policy: str, version: str) -> dict:
    return aws("get-policy-version", "--policy-arn", policy, "--version-id", version)["PolicyVersion"]["Document"]


def check() -> int:
    read_only = json.loads(CONTRACT.read_text(encoding="utf-8"))["ci"]["read_only"]
    policy, pinned = read_only["policy"], read_only["version"]
    try:
        live = aws("get-policy", "--policy-arn", policy)["Policy"]["DefaultVersionId"]
        if live == pinned:
            print(f"read-only-drift: {policy} is still {pinned}")
            return 0
        added = entries(document(policy, live)) - entries(document(policy, pinned))
    except (RuntimeError, KeyError, json.JSONDecodeError) as error:
        print(f"read-only-drift: no verdict: {error}", file=sys.stderr)
        return 2
    found = uncovered(added, read_only)
    if not found:
        print(f"::notice title=read-only-access-version::ReadOnlyAccess is {live}, the contract {pinned}; "
              f"its {len(added)} added entries hold no data read the floor misses. Bump ci.read_only.version.")
        return 0
    for entry in found:
        print(f"::error title={ITEM}::{entry}")
    print(f"::error title={COUNT}::ReadOnlyAccess {live} (contract {pinned}) adds {len(found)} possible data "
          f"read(s) the floor does not refuse: add each to ci.read_only.data_reads, or show it is no data, then bump the version.")
    return 1


def main(argv: list[str]) -> int:
    if argv[1:] != ["check"]:
        print(__doc__, file=sys.stderr)
        return 2
    return check()


if __name__ == "__main__":
    sys.exit(main(sys.argv))
