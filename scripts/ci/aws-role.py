#!/usr/bin/env python3
"""The AWS roles a workflow job assumes, named from the AWS platform contract (SSOT item 8).

`python3 scripts/ci/aws-role.py apply canary` appends to $GITHUB_OUTPUT `region=<the account's region>` and, for each
key under the contract's `ci` or its `deployers.roles`, `<key>=<the role's ARN>`; the job's aws-actions/configure-aws-credentials reads
`steps.aws.outputs.<key>` and `steps.aws.outputs.region`. `--stack <name>` (aws-apply.yml) names the role that applies the
stack instead: `role=`, its session in `seconds=`, and the `minutes=` an apply may take of it. The account, the region, the paths and the role names live
once, in platforms/foundation-platform/config/aws-platform.contract.json, which infra/aws-ci and infra/aws-ci-root
make the roles from; no workflow writes them (tools/conftest/workflow/contracts.rego refuses one that does).
"""

from __future__ import annotations

import json
import os
import pathlib
import sys

CONTRACT = pathlib.Path(__file__).resolve().parents[2] / "platforms/foundation-platform/config/aws-platform.contract.json"


def outputs(contract: dict, keys: list[str]) -> list[str]:
    """The output lines for `keys`. A role is under ci.path, as infra/aws-ci-root/roles.tf makes them, except the IAM
    pipeline role, which infra/aws-ci-root/iam.tf makes under ci.root.path so no ci.path grant matches it."""
    ci = contract["ci"]
    lines = [f"region={contract['region']}"]
    for key in keys:
        path = ci["root"]["path"] if key == "iam" else ci["path"]
        role = (ci["deployers"]["roles"].get(key) or ci[key])["role"]
        lines.append(f"{key}=arn:aws:iam::{contract['account']['id']}:role{path}{role}")
    return lines


def applies(contract: dict, stack: str) -> str:
    """The key of the role that applies `stack`, and for the fixed layer, which only SSO applies, of the one that plans it."""
    ci = contract["ci"]
    if stack in ci["cloudflare"]["stacks"]:
        return "cloudflare"
    if stack == "ci-root":
        return "iam"
    declared = ci["stacks"][stack]
    return "iam" if declared["applied_by"] == "iam" else declared.get("deployer", "apply")


def of_stack(contract: dict, stack: str) -> list[str]:
    key = applies(contract, stack)
    region, role = outputs(contract, [key])
    minutes = (contract["ci"]["deployers"]["roles"].get(key) or contract["ci"][key])["session_minutes"]
    return [region, f"role={role.split('=', 1)[1]}", f"seconds={minutes * 60}", f"minutes={minutes - 10}"]


def main(arguments: list[str]) -> int:
    contract = json.loads(CONTRACT.read_text(encoding="utf-8"))
    match arguments:
        case ["--stack", stack]:
            lines = of_stack(contract, stack)
        case [_, *_]:
            lines = outputs(contract, arguments)
        case _:
            print("usage: aws-role.py <ci role key>... | --stack <name>", file=sys.stderr)
            return 2
    with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as out:
        out.write("".join(f"{line}\n" for line in lines))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
