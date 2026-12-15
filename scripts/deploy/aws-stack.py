#!/usr/bin/env python3
"""Plan or apply one AWS stack of the platform account, the one way CI and the laptop both do (root ADR-0627).

    aws-stack.py plan  <stack> [--commit <sha>|newest] [--no-lock] [--summary <file.md>] [--require-no-changes]
                       [--github-output]
    aws-stack.py apply <stack> [--commit <sha>|newest] [--runtime-commit <sha>] [--summary <file.md>]
    aws-stack.py newest [--ref <ref>]
    aws-stack.py target [--ref <ref>] --workflow <path>
    aws-stack.py pull-request [--ref <ref>]
    aws-stack.py notify <stack> --commit <sha> --run <url>

<stack> is a name of config/aws-platform.contract.json `ci.stacks`, or of `ci.cloudflare.stacks` (the edge stacks, root
ADR-0637). The stack's variables (its `variables`) are
produced here, never typed: the budget's addresses, the VPC's block and the alarm channel's ids are read back
from AWS, the images are the release commit's, verified by scripts/deploy/aws-release-images.py, and a
Lakekeeper stack's environment is the contract's. A variable already in the environment (TF_VAR_<name>) is
left to OpenTofu: the first apply of an account, before there is anything to read back.

What reaches the terminal (in CI, a public log): the plan as resource addresses, actions and the NAMES of the
attributes that change, never a value; the apply's progress lines, without its outputs. OpenTofu's own plan
text, the variables file and the plan file stay in the work directory, and the last two are removed at the
end. In GitHub Actions each value read back is masked before anything else runs.

Every plan is validated before anything is printed or applied, the same in a pull request's plan and an apply's (W131):
each policy document it renders is held under its size limit (oversized) and checked by IAM's own validator, Access
Analyzer ValidatePolicy, which stops the plan on an ERROR finding (invalid); and no delete may take what a resource the plan
keeps still holds while it runs (still_held), which no plan can order and the API refuses.
`--no-lock` (a pull request's plan): the plan role reads the state and writes nothing, not even the lock.
`--require-no-changes`: exit 3 when the plan is not empty (CI's check of the stack only SSO applies).
`--github-output`: write `changes=true|false` and `changed=<JSON list of the addresses that change>` to GITHUB_OUTPUT
(the Lakekeeper canary runs only before a prod apply that changes terraform_data.canary_inputs, root ADR-0633).
A stack the contract names `retired` (root ADR-0633): its apply runs the stack's drop task when it has one, takes the
resources it `keep`s out of its state (another stack adopts them), plans the destroy of the rest and applies it; once
its state is empty there is nothing to do. Its plan is the destroy's plan.
A stack with `snapshot_before_apply` (Lakekeeper prod): a plan that changes the environment's own database instance or
runs work on it (`database_work`) is applied only after a manual RDS snapshot of that instance has become available, so
a bad migration rolls back from it; before anything else the snapshots this step made are held to the newest `keep`,
none older than `retention_days` (root ADR-0633).
`newest`: the newest first-parent commit of <ref> whose release published its AWS image record.
`target` (the aws-apply workflow's first job): print the release this run applies, or nothing. Every run applies the
newest release, whichever release build started it and however that build ended: the workflow keeps one waiting run
and a newer one replaces it, so a run that applied only its own release could replace the run of the release that
should apply and strand it (2026-12-02 02:42Z: a failed build's run replaced the waiting run of 342ebf86). A release
already applied plans empty, so a repeat costs only its plans. Nothing when that release's <path> (the workflow
running) is not <ref>'s: every job checks out the release, so main's workflow would run that release's older scripts
and contracts (2026-12-02 03:13Z: release 9ceef878 under the workflow of e5ddb8ab, which asked its scripts for a flag
and a contract key they did not have yet). The workflow is in the release's change scope, so the commit that changed
it has a release of its own, and that one applies.
`pull-request` (the aws-plan workflow): on a pull request and in the merge queue, plan every stack of `ci.stacks`
without the lock, with the newest release's images, and validate the edge stacks; a pull request keeps one comment
with the plans' names. On any other event (the nightly run), where no plan role is given, validate every stack
without credentials.
`notify` (the aws-apply workflow, when a job fails): one custom notification to the platform's alarm topic, which
AWS Chatbot carries to Slack. It names the stack, the commit and the run, nothing else (the topic's rule,
docs/runbooks/aws-platform.md 'Slack 으로 잇기').
Credentials are the caller's: in CI the role the workflow assumed, on the laptop AWS_PROFILE. `tofu` is the
version contract's (on PATH, or TOFU). `gh` must be able to read attestations (GH_TOKEN, or its login).

An edge stack (the cloudflare-apply workflow, root ADR-0637) is the same with three differences. Its state is in the
R2 bucket `ci.cloudflare.state_bucket` under the stack's `state_key`: the bucket's S3 key pair (the R2 token's id, and
the SHA-256 of its value) goes in a backend config file in the work directory (0600, removed at the end), never in the
AWS_ environment, which is the role's and which OpenTofu's aws_kms key provider encrypts the state with. The Cloudflare
half takes CLOUDFLARE_API_TOKEN. And W119's rules hold (2026-11-23..12-02 a killed front-door apply left its lock and
the host skipped quietly for nine days): a state lock whose holder is a GitHub runner is released, and logged, only
while this run holds the workflow's concurrency group and no other run of the workflow is in progress, which makes its
holder a finished run; a process killed by SIGKILL (exit 137) is named a likely memory kill; the largest process's
memory peak is logged after an apply; and nothing is skipped: a missing secret fails the run.
"""

from __future__ import annotations

import argparse
import concurrent.futures
import datetime
import importlib.util
import io
import json
import os
import hashlib
import pathlib
import re
import shutil
import subprocess
import sys
import tarfile
import urllib.error
import urllib.request
from typing import Callable

# The shared redaction of what a subprocess printed (orchestration/dags/redact.py, W130).
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[2] / "platforms/foundation-platform/orchestration/dags"))
from redact import redact  # noqa: E402

ROOT = pathlib.Path(__file__).resolve().parents[2]
PLATFORM = ROOT / "platforms" / "foundation-platform"
CONTRACT = PLATFORM / "config" / "aws-platform.contract.json"
RELEASE_IMAGES = ROOT / "scripts" / "deploy" / "aws-release-images.py"
SEARCH_DEPTH = 100
# The one-off task runner the stacks share (infra/aws/pre-deploy.sh), and the SQL a retired Lakekeeper stack's drop
# task runs on the database instance it shared (root ADR-0633).
ONE_OFF = PLATFORM / "infra" / "aws" / "pre-deploy.sh"
# A manual snapshot this script made before an apply: <instance>-pre-apply-<commit 12>-<UTC yyyymmddhhmm>.
SNAPSHOT_MARK = "-pre-apply-"
# An edge stack's credentials (root ADR-0637): the environment secrets of GitHub environment cloudflare-prod.
EDGE_SECRETS = ("CLOUDFLARE_API_TOKEN", "CLOUDFLARE_ACCOUNT_ID", "PERFECTORY_CI_TOFU_STATE_TOKEN_ID",
                "PERFECTORY_CI_TOFU_STATE_TOKEN")
CLOUDFLARE_API = "https://api.cloudflare.com/client/v4"
EDGE_WORKFLOW = ".github/workflows/cloudflare-apply.yml"
# Who applies a stack in CI: `ci` the apply role, `iam` the IAM pipeline role (infra/aws-ci, root ADR-0640). `sso` is the
# laptop's only (infra/aws-ci-root, infra/aws-mail-root).
APPLIED_IN_CI = ("ci", "iam")
# OpenTofu names a lock's holder `<user>@<hostname>`; a GitHub-hosted runner's user is `runner`.
LOCK_INFO = re.compile(r"Lock Info:\s*\n\s*ID:\s+(\S+).*?\n\s*Who:\s+([^@\s]+)@(\S+)", re.DOTALL)


def contract() -> dict:
    return json.loads(CONTRACT.read_text(encoding="utf-8"))


def stacks(c: dict) -> dict[str, dict]:
    """Every stack this script plans or applies: the AWS stacks (`ci.stacks`), the CI identity's fixed layer
    (`ci.root`, ci-root: only the SSO profile applies it, root ADR-0640) and the edge stacks (`ci.cloudflare.stacks`,
    marked `edge`), which CI applies with the role perfectory-ci-cloudflare."""
    root = {"ci-root": {"dir": c["ci"]["root"]["dir"], "applied_by": "sso", "variables": []},
            # The SES SMTP user's key (contract identity.smtp, W130c): SSO only, its state encrypted with a key only
            # the SSO roles use; no CI job plans it.
            "mail-root": {"dir": c["identity"]["smtp"]["dir"], "applied_by": "sso", "variables": [], "unplanned_by_ci": True}}
    edge = {name: {**stack, "edge": True, "applied_by": "ci"} for name, stack in c["ci"]["cloudflare"]["stacks"].items()}
    return {**c["ci"]["stacks"], **root, **edge}


def fail(message: str) -> SystemExit:
    return SystemExit(f"FAIL aws-stack: {message}")


def in_actions() -> bool:
    return os.environ.get("GITHUB_ACTIONS") == "true"


def mask(values: list[str]) -> None:
    """GitHub Actions replaces each value with *** in every later line of the log."""
    if in_actions():
        for value in values:
            if value:
                print(f"::add-mask::{value}", flush=True)


def aws(*args: str) -> str:
    """The AWS CLI, retrying a throttled call with the SDKs' adaptive mode unless the caller chose another
    (https://docs.aws.amazon.com/sdkref/latest/guide/feature-retry-behavior.html): ValidatePolicy is throttled at
    under a burst (W131, 2026-12-05: TooManyRequestsException after the default retries)."""
    env = {"AWS_RETRY_MODE": "adaptive", "AWS_MAX_ATTEMPTS": "20", **os.environ}
    result = subprocess.run(["aws", *args, "--output", "json"], capture_output=True, text=True, encoding="utf-8", check=False,
                            env=env)
    if result.returncode != 0:
        raise fail(f"aws {' '.join(args[:2])} failed: {redact(result.stderr).strip()[-600:]}")
    return result.stdout


def release_images() -> object:
    spec = importlib.util.spec_from_file_location("aws_release_images", RELEASE_IMAGES)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


# The release variables aws-release-images.py writes (its VARIABLES, the one list); code_location_image is a
# Lakekeeper stack's name for one.
RELEASE_VARIABLES = frozenset(release_images().VARIABLES)
# The release's commit itself, for a stack that runs it (infra/aws ai-node.tf's association, root ADR-0643).
COMMIT_VARIABLE = "release_commit"


# --- the variables --------------------------------------------------------------------------------------


def budget_alert_emails(c: dict, _: dict) -> list[str]:
    """The addresses the budget mails now, every notification's."""
    budget = c["budget"]["name"]
    account = c["account"]["id"]
    notifications = json.loads(aws("budgets", "describe-notifications-for-budget", "--account-id", account, "--budget-name", budget))["Notifications"]
    addresses: set[str] = set()
    for notification in notifications:
        subscribers = json.loads(aws("budgets", "describe-subscribers-for-notification", "--account-id", account, "--budget-name", budget,
                                     "--notification", json.dumps(notification)))["Subscribers"]
        addresses |= {subscriber["Address"] for subscriber in subscribers if subscriber["SubscriptionType"] == "EMAIL"}
    if not addresses:
        raise fail(f"the budget {budget} mails nobody; on an account's first apply give TF_VAR_budget_alert_emails")
    mask(sorted(addresses))
    return sorted(addresses)


def vpc_cidr(c: dict, _: dict) -> str:
    vpcs = json.loads(aws("ec2", "describe-vpcs", "--region", c["region"], "--filters", "Name=tag:Name,Values=perfectory-platform"))["Vpcs"]
    if len(vpcs) != 1:
        raise fail(f"{len(vpcs)} VPCs are named perfectory-platform; on an account's first apply give TF_VAR_vpc_cidr")
    mask([vpcs[0]["CidrBlock"]])
    return vpcs[0]["CidrBlock"]


def slack(field: str) -> Callable[[dict, dict], str]:
    def read(c: dict, _: dict) -> str:
        chatbot = c["alarms"]["chatbot"]
        configurations = json.loads(aws("chatbot", "describe-slack-channel-configurations", "--region", chatbot["control_region"]))["SlackChannelConfigurations"]
        named = [configuration for configuration in configurations if configuration["ConfigurationName"] == chatbot["configuration_name"]]
        if len(named) != 1:
            raise fail(f"no alarm channel {chatbot['configuration_name']}; connect Slack first (docs/runbooks/aws-platform.md)")
        mask([named[0][field]])
        return named[0][field]
    return read


def environment(_: dict, stack: dict) -> str:
    return stack["environment"]


def edge_secret(name: str) -> str:
    value = os.environ.get(name, "")
    if not value:
        raise fail(f"no {name}: the edge stacks run with the secrets of GitHub environment cloudflare-prod "
                   f"({', '.join(EDGE_SECRETS)}; docs/runbooks/edge-settings.md)")
    return value


def account_id(_: dict, __: dict) -> str:
    value = edge_secret("CLOUDFLARE_ACCOUNT_ID")
    mask([value])
    return value


def state_kms_key_id(c: dict, _: dict) -> str:
    return c["ci"]["cloudflare"]["state_key_alias"]


def state_kms_region(c: dict, _: dict) -> str:
    return c["region"]


def workers_subdomain(c: dict, stack: dict) -> str:
    """The account's workers.dev subdomain (the preview door's origin), read from the API."""
    request = urllib.request.Request(f"{CLOUDFLARE_API}/accounts/{account_id(c, stack)}/workers/subdomain",
                                     headers={"Authorization": f"Bearer {edge_secret('CLOUDFLARE_API_TOKEN')}"})
    try:
        with urllib.request.urlopen(request, timeout=30) as response:
            value = json.loads(response.read())["result"]["subdomain"]
    except urllib.error.HTTPError as error:
        raise fail(f"reading the workers.dev subdomain answered HTTP {error.code}") from None
    mask([value])
    return value


# The IAM pipeline's stack records the commit whose files it applied (its newest change, last_change), so no run applies
# an older one over it (W133, 2026-12-09: aws-apply applied its release's infra/aws-ci, older than #2104's, which the
# coordinator had applied, and every plan failed). Applied from the checkout's HEAD: main, never the release.
SOURCE_VARIABLE = "source_commit"


def source_commit(c: dict, stack: dict) -> str:
    return last_change(c, stack, "HEAD")


def source_verdict(recorded: str | None, candidate: str) -> str:
    """What the state's record (`recorded`, the source_commit of what is applied) says of this checkout's files
    (`candidate`, the newest change to them at or below HEAD): `apply` when the record is none, the same or older (a
    rollback by another run leaves an older one, W133 2026-12-09); `skip` only when it is newer, which an apply would
    undo. A record outside this history (neither older nor newer: a hand apply of another line, or a commit this
    checkout has not fetched) fails, naming it, rather than skipping every run after it."""
    if not recorded or recorded == candidate:
        return "apply"

    def ancestor(older: str, newer: str) -> bool:
        return subprocess.run(["git", "-C", str(ROOT), "merge-base", "--is-ancestor", older, newer], capture_output=True,
                              check=False).returncode == 0

    if ancestor(recorded, candidate):
        return "apply"
    if ancestor(candidate, recorded):
        return "skip"
    raise fail(f"the state records {recorded}, which is neither older nor newer than {candidate} in main's history: "
               "apply infra/aws-ci from a commit of main (docs/runbooks/aws-platform.md) and the next run compares again")


def recorded_source(stack_dir: pathlib.Path, env: dict, inputs: pathlib.Path) -> str | None:
    """The source_commit the stack's state holds, or None when it holds none (a state from before the output). Any
    other failure to read it fails: an unread record must not let older files through."""
    shown = subprocess.run(tofu_args("output", "-no-color", "-raw", SOURCE_VARIABLE, inputs=inputs), cwd=stack_dir,
                           env=env, capture_output=True, text=True, encoding="utf-8", check=False)
    value = shown.stdout.strip()
    if shown.returncode == 0 and re.fullmatch(r"[0-9a-f]{40}", value):
        return value
    if re.search(r"not found|no outputs", shown.stdout + shown.stderr, re.IGNORECASE):
        return None
    raise fail(f"could not read the commit the state recorded: {redact(shown.stderr).strip()[-300:]}")


PRODUCERS: dict[str, Callable[[dict, dict], object]] = {
    SOURCE_VARIABLE: source_commit,
    "budget_alert_emails": budget_alert_emails,
    "vpc_cidr": vpc_cidr,
    "slack_team_id": slack("SlackTeamId"),
    "slack_channel_id": slack("SlackChannelId"),
    "environment": environment,
    "account_id": account_id,
    "state_kms_key_id": state_kms_key_id,
    "state_kms_region": state_kms_region,
    "workers_subdomain": workers_subdomain,
}


def images(commit: str, runtime_commit: str | None, work: pathlib.Path) -> dict[str, str]:
    """The release's verified images by digest (aws-release-images.py writes them only after every check)."""
    out = work / "release.tfvars.json"
    command = [sys.executable, str(RELEASE_IMAGES), commit, "--out", str(out)]
    if runtime_commit:
        command += ["--runtime-commit", runtime_commit]
    if subprocess.run(command, check=False).returncode != 0:
        raise fail(f"the images of {commit} are not verified")
    return json.loads(out.read_text(encoding="utf-8"))


def variables(c: dict, stack: dict, commit: str | None, runtime_commit: str | None, work: pathlib.Path) -> dict[str, object]:
    wanted = [name for name in stack["variables"] if f"TF_VAR_{name}" not in os.environ]
    values: dict[str, object] = {}
    if RELEASE_VARIABLES & set(wanted) or "code_location_image" in wanted:
        if not commit:
            raise fail("this stack runs the release's images: give --commit")
        release = images(commit, runtime_commit, work)
        values |= {name: release[name] for name in wanted if name in RELEASE_VARIABLES}
        if "code_location_image" in wanted:
            values["code_location_image"] = release["dagster_image"]
    # The release's own commit (the AI node's association runs its playbook, infra/aws ai-node.tf, root ADR-0643).
    if COMMIT_VARIABLE in wanted:
        if not commit:
            raise fail("this stack runs the release's commit: give --commit")
        values[COMMIT_VARIABLE] = commit
    for name in wanted:
        if name in values:
            continue
        if name not in PRODUCERS:
            raise fail(f"nothing produces the variable {name}; add it to PRODUCERS")
        values[name] = PRODUCERS[name](c, stack)
    return values


# --- the plan's names ----------------------------------------------------------------------------------


def changes(plan: dict) -> list[dict]:
    """Each resource the plan changes: its address, actions and the names (never the values) of what changes."""
    found = []
    for change in plan.get("resource_changes", []):
        actions = change["change"]["actions"]
        if actions in (["no-op"], ["read"]):
            continue
        before = change["change"].get("before") or {}
        after = change["change"].get("after") or {}
        unknown = change["change"].get("after_unknown") or {}
        attributes: list[str] = []
        if actions == ["update"]:
            attributes = sorted(key for key in set(before) | set(after) | set(unknown)
                                if before.get(key) != after.get(key) or unknown.get(key) is True)
        forcing = sorted({str(path[0]) for path in change["change"].get("replace_paths", []) if path})
        found.append({"address": change["address"], "actions": actions, "attributes": attributes, "forces_replacement": forcing})
    return found


# The size limits of the policy documents the stacks write, and the share of each a plan may fill (W128, 2026-12-04:
# the CI apply role's one inline policy reached 10,835 characters and its SSO apply was refused). IAM counts characters
# and no white space (https://docs.aws.amazon.com/IAM/latest/UserGuide/reference_iam-quotas.html: a managed policy
# 6,144, a role's inline policies 10,240 all told, a role's trust 2,048 by default); KMS takes a key policy of 32 KB
# (https://docs.aws.amazon.com/kms/latest/developerguide/resource-limits.html) and Secrets Manager a resource policy of
# 20 KB, both counted as sent.
POLICY_LIMITS = {
    "aws_iam_policy": ("policy", 6144, True),
    "aws_iam_role": ("assume_role_policy", 2048, True),
    "aws_kms_key": ("policy", 32768, False),
    "aws_secretsmanager_secret_policy": ("policy", 20480, False),
}
INLINE_ROLE_LIMIT = 10240
POLICY_MARGIN = 0.9


def policy_size(document: str, iam: bool) -> int:
    """The size a service counts: IAM's characters without white space outside the strings, or the bytes as sent."""
    return len(json.dumps(json.loads(document), separators=(",", ":"))) if iam else len(document.encode("utf-8"))


def oversized(plan: dict) -> list[str]:
    """Each policy document the plan leaves above POLICY_MARGIN of its limit (a role's inline policies all told), by
    address and size, never its content. A document the plan cannot know before the apply is not measured."""
    found, inline = [], {}
    for change in plan.get("resource_changes", []):
        after = change["change"].get("after")
        if not after:
            continue
        kind = change.get("type") or change["address"].split(".")[0]
        if kind == "aws_iam_role_policy" and isinstance(after.get("policy"), str):
            inline.setdefault(after.get("role") or change["address"], []).append((change["address"], policy_size(after["policy"], True)))
            continue
        if kind not in POLICY_LIMITS:
            continue
        attribute, limit, iam = POLICY_LIMITS[kind]
        document = after.get(attribute)
        if isinstance(document, str) and document and policy_size(document, iam) > limit * POLICY_MARGIN:
            found.append(f"{change['address']} {attribute}: {policy_size(document, iam)} of {limit}")
    for role, policies in sorted(inline.items()):
        size = sum(each for _, each in policies)
        if size > INLINE_ROLE_LIMIT * POLICY_MARGIN:
            found.append(f"role {role}'s inline policies ({', '.join(address for address, _ in policies)}): {size} of {INLINE_ROLE_LIMIT}")
    return found


def sent_policies(plan: dict) -> list[tuple[str, str, str]]:
    """Each policy document the plan creates or updates, as (where, its validation type, the document): found by its
    shape, a JSON object with a Statement, in any attribute of any resource, so no list of types is kept. A trust
    policy is validated as one; an IAM resource's other documents are identity policies, any other a resource policy.
    A document the plan cannot know before the apply is not in `after` and so not here."""
    def walk(value: object, where: str):
        if isinstance(value, dict):
            for key, inner in value.items():
                yield from walk(inner, f"{where}.{key}")
        elif isinstance(value, list):
            for index, inner in enumerate(value):
                yield from walk(inner, f"{where}[{index}]")
        elif isinstance(value, str) and value.lstrip().startswith("{"):
            try:
                document = json.loads(value)
            except ValueError:
                return
            if isinstance(document, dict) and "Statement" in document:
                yield where, value

    found = []
    for change in plan.get("resource_changes", []):
        if change.get("mode") == "data" or not {"create", "update"} & set(change["change"]["actions"]):
            continue
        kind = change.get("type") or change["address"].split(".")[0]
        for where, document in walk(change["change"].get("after") or {}, change["address"]):
            if where.endswith(".assume_role_policy"):
                found.append((where, "TRUST", document))
            else:
                found.append((where, "IDENTITY_POLICY" if kind.startswith("aws_iam_") else "RESOURCE_POLICY", document))
    return found


def invalid(plan: dict, region: str) -> list[str]:
    """IAM's own validation of every policy document the plan sends (IAM Access Analyzer ValidatePolicy,
    https://docs.aws.amazon.com/access-analyzer/latest/APIReference/API_ValidatePolicy.html; it takes the document alone
    and reads nothing of the account): each ERROR finding, by where and code. An ERROR is a document IAM refuses, or a
    statement that can never grant what it names, such as an action that does not exist
    (https://docs.aws.amazon.com/IAM/latest/UserGuide/access-analyzer-reference-policy-checks.html). W131, 2026-12-05:
    the edge role's front-door policy granted cloudfront:CreateDistributionWithTags, which is no action."""
    def errors(sent: tuple[str, str, str]) -> list[str]:
        where, kind, document = sent
        typed = (["--policy-type", "RESOURCE_POLICY", "--validate-policy-resource-type", "AWS::IAM::AssumeRolePolicyDocument"]
                 if kind == "TRUST" else ["--policy-type", kind])
        findings = json.loads(aws("accessanalyzer", "validate-policy", "--region", region, *typed,
                                  "--policy-document", document))["findings"]
        return [f"{where}: {finding['issueCode']} ({finding['findingDetails']})" for finding in findings
                if finding["findingType"] == "ERROR"]

    with concurrent.futures.ThreadPoolExecutor(max_workers=4) as pool:
        return [error for found in pool.map(errors, sent_policies(plan)) for error in found]


# What a resource holds while it runs, which the API frees only once its running tasks stop, so no plan can order a delete
# of it after the holder's update: each is (the deleted type, the holder's type, the holder's block and its attribute
# naming the deleted object's ARN). aws-apply 48494756904, 48498917849 and 48500656364 (2026-12-10): identity's ECS
# service took its Cloud Map registration off in the same apply that deleted the name, its old tasks stayed registered
# until the new ones replaced them, and DeleteService failed with ResourceInUse ("Service contains registered
# instances") three applies in a row.
RUNTIME_HOLDS = (
    ("aws_service_discovery_service", "aws_ecs_service", "service_registries", "registry_arn"),
)


def still_held(plan: dict) -> list[str]:
    """Each delete (or replace) of what a resource the plan keeps held before it, by both addresses, never a value.
    A holder the plan deletes or replaces is no hold: its old service is deleted first and waits for its tasks."""
    every = plan.get("resource_changes", [])
    found = []
    for deleted, holder, block, attribute in RUNTIME_HOLDS:
        gone = {(change["change"].get("before") or {}).get("arn"): change["address"] for change in every
                if change.get("type") == deleted and "delete" in change["change"]["actions"]}
        gone.pop(None, None)
        for change in every:
            if change.get("type") != holder or "delete" in change["change"]["actions"]:
                continue
            for entry in (change["change"].get("before") or {}).get(block) or []:
                if entry.get(attribute) in gone:
                    found.append(f"{gone[entry[attribute]]} while {change['address']}'s running tasks are still registered in it")
    return found


def outputs_changing(plan: dict) -> list[str]:
    return sorted(name for name, change in plan.get("output_changes", {}).items() if change["actions"] != ["no-op"])


def action_word(actions: list[str]) -> str:
    if actions in (["delete", "create"], ["create", "delete"]):
        return "replace"
    return "+".join(actions)


def render(stack: str, found: list[dict], outputs: list[str]) -> str:
    counts = {word: sum(1 for item in found if action_word(item["actions"]) == word) for word in ("create", "update", "replace", "delete")}
    if not found and not outputs:
        return f"#### `{stack}`: no changes\n"
    head = ", ".join(f"{count} to {word}" for word, count in counts.items() if count) or "outputs only"
    lines = [f"#### `{stack}`: {head}", "", "| Resource | Action | Attributes (names only) |", "| --- | --- | --- |"]
    for item in found:
        names = item["attributes"] or item["forces_replacement"]
        lines.append(f"| `{item['address']}` | {action_word(item['actions'])} | {', '.join(f'`{name}`' for name in names)} |")
    if outputs:
        lines += ["", "Outputs that change: " + ", ".join(f"`{name}`" for name in outputs)]
    return "\n".join(lines) + "\n"


# --- OpenTofu ------------------------------------------------------------------------------------------


def tofu_binary() -> str:
    binary = os.environ.get("TOFU") or shutil.which("tofu")
    if not binary:
        raise fail("no tofu: install the version contract's OpenTofu (tools/technology-versions.contract.json)")
    return binary


def tofu_args(command: str, *args: str, inputs: pathlib.Path | None) -> list[str]:
    """Every OpenTofu command line of a stack: the binary, the command's words, the stack's variables, then `args`.

    OpenTofu evaluates a stack's backend and encryption blocks from its variables in every command that loads the
    configuration, before it reads a state or a plan (1.13.10 internal/command/apply.go: c.Encryption before
    LoadPlanFile), and a saved plan's apply takes them as SetVariables held to the planned values
    (internal/backend/local/backend_local.go). Each command built without them failed once: `state list` on the
    Lakekeeper dev rig's backend key (2026-12-02 05:00Z), `show` (#1948) and `apply` (#1956, W123l) of the encrypted edge
    stacks. So no call names its own -var-file: `inputs` is the plan's variables file, and None only for the
    no-backend validation and its mocked tests (validate_every_stack), which read no state. test_aws_stack_script
    enumerates every call."""
    words = command.split()
    if inputs is None:
        if not (words in (["validate"], ["test"]) or (words == ["init"] and "-backend=false" in args)):
            raise ValueError(f"tofu {command} reads the stack's state or plan: it needs the stack's variables")
        return [tofu_binary(), *words, *args]
    return [tofu_binary(), *words, f"-var-file={inputs}", *args]


def tofu(stack_dir: pathlib.Path, env: dict, command: str, *args: str, inputs: pathlib.Path | None, stdout=None) -> int:
    return subprocess.run(tofu_args(command, *args, inputs=inputs), cwd=stack_dir, env=env, stdout=stdout,
                          check=False).returncode


def killed(code: int, what: str) -> None:
    """Exit 137 (SIGKILL) names itself (W119): on a runner the likeliest killer is the memory limit."""
    if code in (137, -9):
        raise fail(f"{what} was killed (exit 137, SIGKILL), most likely out of memory")


def memory_peak(name: str) -> None:
    """The largest process's resident peak among the OpenTofu processes this step ran (W119: logged on every apply,
    so a limit is set from a measurement, not a guess)."""
    try:
        import resource  # POSIX only
    except ImportError:  # Windows: the laptop applies the SSO stacks (W123k: the apply succeeded, then this crashed)
        return
    print(f"aws-stack: {name}: memory peak {resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss // 1024} MiB "
          "(the largest process)", flush=True)


def work_root() -> pathlib.Path:
    if os.environ.get("RUNNER_TEMP"):
        return pathlib.Path(os.environ["RUNNER_TEMP"]) / "aws-stack"
    return pathlib.Path.home() / ".cache" / "perfectory" / "tofu"


def account_is_the_contract_s(c: dict) -> None:
    account = json.loads(aws("sts", "get-caller-identity"))["Account"]
    if account != c["account"]["id"]:
        raise fail(f"the credentials are for account {account}, not the contract's {c['account']['id']}")


def run(arguments: argparse.Namespace) -> int:
    c = contract()
    every = stacks(c)
    if arguments.stack not in every:
        raise fail(f"no stack {arguments.stack} in ci.stacks or ci.cloudflare.stacks ({', '.join(every)})")
    stack = every[arguments.stack]
    if arguments.command == "apply" and stack["applied_by"] not in APPLIED_IN_CI and in_actions():
        raise fail(f"{arguments.stack} is applied only with the SSO profile (root ADR-0627, ADR-0640); CI plans it")
    account_is_the_contract_s(c)
    commit = newest(arguments.ref) if arguments.commit == "newest" else arguments.commit

    work = work_root() / arguments.stack
    work.mkdir(parents=True, exist_ok=True)
    env = dict(os.environ, TF_DATA_DIR=str(work / "data"), TF_IN_AUTOMATION="1", TF_INPUT="0",
               TF_PLUGIN_CACHE_DIR=str(work_root() / "plugins"))
    pathlib.Path(env["TF_PLUGIN_CACHE_DIR"]).mkdir(parents=True, exist_ok=True)
    # A rollback applies the stack as an earlier commit had it (`--tree`, the files `rollback` took from that commit).
    stack_dir = (pathlib.Path(arguments.tree) if arguments.tree else ROOT) / PLATFORM.relative_to(ROOT) / stack["dir"]
    inputs, plan_file, backend = work / "inputs.tfvars.json", work / "plan", work / "backend.hcl"
    try:
        inputs.write_text(json.dumps(variables(c, stack, commit, arguments.runtime_commit, work)), encoding="utf-8")
        inputs.chmod(0o600)
        backend_config = []
        if stack.get("edge"):
            edge_backend(c, stack, backend)
            backend_config = [f"-backend-config={backend}"]
        with (work / "init.log").open("w", encoding="utf-8") as log:
            if tofu(stack_dir, env, "init", "-no-color", "-input=false", "-lockfile=readonly", "-reconfigure",
                    *backend_config, inputs=inputs, stdout=log) != 0:
                raise fail(f"tofu init of {arguments.stack} failed (its errors are above)")
        if arguments.command == "apply" and SOURCE_VARIABLE in stack["variables"]:
            recorded = recorded_source(stack_dir, env, inputs)
            candidate = json.loads(inputs.read_text(encoding="utf-8")).get(SOURCE_VARIABLE) or os.environ.get(f"TF_VAR_{SOURCE_VARIABLE}")
            if arguments.github_output:
                with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as handle:
                    handle.write(f"previous={recorded or ''}\n")
            if not arguments.rollback and source_verdict(recorded, candidate) == "skip":
                print(f"aws-stack: {arguments.stack} stays as applied from {recorded}: this checkout's files ({candidate}) "
                      f"are older, so nothing is applied", flush=True)
                if arguments.github_output:
                    with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as handle:
                        handle.write("changes=false\nchanged=[]\n")
                return 0
        lock = [] if not arguments.no_lock else ["-lock=false"]
        retired = stack.get("retired")
        if retired and arguments.command == "apply":
            if not in_state(stack_dir, env, inputs):
                print(f"aws-stack: {arguments.stack} is retired and its state is empty: nothing to apply", flush=True)
                return 0
            if retired.get("drop_task"):
                drop(c, stack, stack_dir, env, retired["drop_task"], inputs)
            kept = [address for address in retired.get("keep", []) if address in in_state(stack_dir, env, inputs)]
            if kept and tofu(stack_dir, env, "state rm", "-no-color", *kept, inputs=inputs) != 0:
                raise fail(f"could not take {', '.join(kept)} out of {arguments.stack}'s state")
        destroy = ["-destroy"] if retired else []
        plan_command = tofu_args("plan", "-no-color", "-input=false", "-detailed-exitcode", *destroy, *lock,
                                 f"-out={plan_file}", inputs=inputs)
        planned, errors = tofu_plan(stack_dir, env, work, plan_command)
        held = stale_lock(errors) if planned not in (0, 2) and stack.get("edge") else None
        if held:
            if tofu(stack_dir, env, "force-unlock", "-force", held, inputs=inputs) != 0:
                raise fail(f"could not release the state lock {held} of {arguments.stack}")
            print(f"aws-stack: {arguments.stack}: released the state lock {held}, held by a runner of a finished run "
                  f"of {EDGE_WORKFLOW} (W119)", flush=True)
            planned, errors = tofu_plan(stack_dir, env, work, plan_command)
        killed(planned, f"tofu plan of {arguments.stack}")
        if planned not in (0, 2):
            raise fail(f"tofu plan of {arguments.stack} failed (its errors are above)")
        shown = subprocess.run(tofu_args("show", "-json", str(plan_file), inputs=inputs), cwd=stack_dir,
                               env=env, capture_output=True, text=True, encoding="utf-8", check=False)
        if shown.returncode != 0:
            raise fail(f"tofu show of {arguments.stack}'s plan failed: {redact(shown.stderr).strip()}")
        plan = json.loads(shown.stdout)
        too_big = oversized(plan)
        if too_big:
            raise fail(f"{arguments.stack}: a policy is above {POLICY_MARGIN:.0%} of its size limit, which an apply would be refused "
                       f"or soon be: {'; '.join(too_big)}. Split it (a role takes up to 10 managed policies, as infra/aws-ci roles.tf does)")
        wrong = invalid(plan, c["region"])
        if wrong:
            raise fail(f"{arguments.stack}: IAM's policy validation refuses what the apply would send: {'; '.join(wrong)}")
        holds = still_held(plan)
        if holds:
            raise fail(f"{arguments.stack}: the apply would delete what running tasks still hold, which the API refuses: "
                       f"{'; '.join(holds)}. Take the hold off in one change and delete in the next, once its apply has run")
        found, outputs = changes(plan), outputs_changing(plan)
        summary = render(arguments.stack, found, outputs)
        print(summary, flush=True)
        if arguments.summary:
            with open(arguments.summary, "a", encoding="utf-8") as handle:
                handle.write(summary + "\n")
        if arguments.github_output:
            with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as handle:
                handle.write(f"changes={'true' if planned == 2 else 'false'}\n")
                handle.write(f"changed={json.dumps([change['address'] for change in found])}\n")
        if arguments.command == "plan":
            if arguments.require_no_changes and planned == 2:
                if stack["applied_by"] in APPLIED_IN_CI:
                    print(f"FAIL aws-stack: {arguments.stack} differs from what main applies: a hand edit (drift) or an "
                          f"apply that has not converged (root ADR-0637)", file=sys.stderr)
                else:
                    print(f"FAIL aws-stack: {arguments.stack} has changes that only an SSO apply makes (docs/runbooks/aws-platform.md)", file=sys.stderr)
                return 3
            return 0
        if planned == 0:
            print(f"aws-stack: {arguments.stack} has nothing to apply", flush=True)
            return 0
        if stack.get("snapshot_before_apply"):
            snapshot(c, stack, commit, database_work(stack, found))
        code = apply(stack_dir, env, plan_file, work, arguments.stack, inputs)
        if after_apply(arguments.stack):
            print(after_apply(arguments.stack), flush=True)
        return code
    finally:
        for path in (inputs, plan_file, backend, work / "release.tfvars.json"):
            path.unlink(missing_ok=True)


def after_apply(name: str) -> str | None:
    """What the same SSO session applies next. Layer 0 (ci-root) comes with the layer-1 grants that read or use it, and
    CI's ci job applies those only when its aws-apply run is neither queued nor cancelled: until then every plan of
    ci-root is refused (2026-12-09, W133: the plan role could not read the new SSM document)."""
    if name == "ci-root":
        return ("aws-stack: next, in this same SSO session: python3 scripts/deploy/aws-stack.py apply ci "
                "(layer 1's grants for what layer 0 just made; docs/runbooks/aws-platform.md)")
    return None


def tofu_plan(stack_dir: pathlib.Path, env: dict, work: pathlib.Path, command: list[str]) -> tuple[int, str]:
    """`tofu plan`: its text to the work directory's log, its errors to the terminal and back to the caller."""
    with (work / "plan.log").open("w", encoding="utf-8") as log:
        result = subprocess.run(command, cwd=stack_dir, env=env, stdout=log, stderr=subprocess.PIPE,
                                text=True, encoding="utf-8", check=False)
    sys.stderr.write(redact(result.stderr))
    sys.stderr.flush()
    return result.returncode, result.stderr


def edge_backend(c: dict, stack: dict, path: pathlib.Path) -> None:
    """The edge stack's backend config: the R2 state bucket, the stack's key, the account's endpoint and the bucket's
    S3 key pair (R2: the token's id, and the SHA-256 of its value), in a file only this user reads. OpenTofu's S3
    backend takes the session token only from its own `token` setting, so the role's AWS_SESSION_TOKEN never joins
    this key pair (opentofu v1.13.10 internal/backend/remote-state/s3/backend.go, aws-sdk-go-base v2.0.0-beta.74
    aws_config.go)."""
    account = edge_secret("CLOUDFLARE_ACCOUNT_ID")
    key_id = edge_secret("PERFECTORY_CI_TOFU_STATE_TOKEN_ID")
    secret = hashlib.sha256(edge_secret("PERFECTORY_CI_TOFU_STATE_TOKEN").encode()).hexdigest()
    mask([account, key_id, secret])
    path.touch(mode=0o600)
    path.chmod(0o600)
    path.write_text(f'bucket = "{c["ci"]["cloudflare"]["state_bucket"]}"\nkey = "{stack["state_key"]}"\n'
                    f'endpoints = {{ s3 = "https://{account}.r2.cloudflarestorage.com" }}\n'
                    f'access_key = "{key_id}"\nsecret_key = "{secret}"\n', encoding="utf-8")


def stale_lock(errors: str) -> str | None:
    """The ID of an edge state lock that a finished run of the edge workflow left, from a failed plan's errors; None
    for any other failure or holder (W119, root ADR-0637 §8). The holder is a GitHub runner (`runner@…`); this run is
    the workflow's, so it holds the workflow's concurrency group; and no other run of the workflow is in progress. Then
    the holder's run has finished: a killed or timed-out job leaves its lock, and nothing else releases it. A lock
    held by anyone else (an SSO apply from a laptop) stays the error it is."""
    found = LOCK_INFO.search(errors)
    if found is None or found.group(2) != "runner" or not in_actions():
        return None
    if f"/{EDGE_WORKFLOW}@" not in os.environ.get("GITHUB_WORKFLOW_REF", ""):
        return None
    running = gh(f"repos/{os.environ['GITHUB_REPOSITORY']}/actions/workflows/{pathlib.PurePosixPath(EDGE_WORKFLOW).name}/runs?status=in_progress",
                 "--jq", ".workflow_runs[].id").split()
    if set(running) - {os.environ.get("GITHUB_RUN_ID", "")}:
        print(f"aws-stack: the state lock {found.group(1)} stays: another run of {EDGE_WORKFLOW} is in progress", flush=True)
        return None
    return found.group(1)


def apply(stack_dir: pathlib.Path, env: dict, plan_file: pathlib.Path, work: pathlib.Path, name: str,
          inputs: pathlib.Path) -> int:
    """Apply the saved plan, with the variables (tofu_args); its progress reaches the terminal, its outputs only the log
    in the work directory."""
    process = subprocess.Popen(tofu_args("apply", "-no-color", "-input=false", str(plan_file), inputs=inputs),
                               cwd=stack_dir, env=env, stdout=subprocess.PIPE, text=True, encoding="utf-8")
    showing = True
    with (work / "apply.log").open("w", encoding="utf-8") as log:
        for line in process.stdout:
            log.write(redact(line))
            if line.strip() == "Outputs:":
                showing = False
            if showing:
                print(redact(line), end="", flush=True)
    code = process.wait()
    memory_peak(name)
    killed(code, f"tofu apply of {name}")
    if code != 0:
        raise fail(f"tofu apply of {name} failed (its errors are above)")
    print(f"aws-stack: {name} applied", flush=True)
    return 0


# --- a retired stack and the snapshot before an apply (root ADR-0633) -------------------------------------


def in_state(stack_dir: pathlib.Path, env: dict, inputs: pathlib.Path) -> list[str]:
    """The resource addresses of the stack's state (empty once it is destroyed). Every command that reads the state
    takes the variables: a Lakekeeper stack's backend key is its environment's (`local.env.state_key`, evaluated early
    from `var.environment`), so without them OpenTofu cannot find the state (2026-12-02 05:00Z: the dev rig's first
    retirement failed at `tofu state list`)."""
    listed = subprocess.run(tofu_args("state list", inputs=inputs), cwd=stack_dir, env=env,
                            capture_output=True, text=True, encoding="utf-8", check=False)
    if listed.returncode != 0:
        raise fail(f"tofu state list failed: {redact(listed.stderr).strip()}")
    return listed.stdout.split()


def lakekeeper_environment(stack: dict) -> dict:
    return json.loads((PLATFORM / "config" / f"lakekeeper-{stack['environment']}.contract.json").read_text(encoding="utf-8"))


def drop_overrides(container: str, sql: str) -> str:
    """ECS RunTask overrides: the bootstrap container runs `sql` (from its environment, never a command line) instead
    of its bootstrap; the logins, database names and the master password are the definition's own."""
    return json.dumps({"containerOverrides": [{
        "name": container,
        "command": ["printf '%s' \"$DROP_SQL\" | psql --no-psqlrc --file -"],
        "environment": [{"name": "DROP_SQL", "value": sql}],
    }]})


def drop(c: dict, stack: dict, stack_dir: pathlib.Path, env: dict, task: dict, inputs: pathlib.Path) -> None:
    """Run the retired stack's drop task: its bootstrap task definition with the drop SQL (the databases and logins it
    made on an instance it shared, which no destroy of its own resources removes). Idempotent."""
    name = lakekeeper_environment(stack)["name"]
    subnets = subprocess.run(tofu_args("output", "-raw", "subnets", inputs=inputs), cwd=stack_dir, env=env,
                             capture_output=True, text=True, encoding="utf-8", check=False).stdout.strip()
    group = aws("ec2", "describe-security-groups", "--region", c["region"], "--filters",
                f"Name=group-name,Values={name}-{task['security_group']}", "--query", "SecurityGroups[0].GroupId",
                "--output", "text").strip()
    if not subnets or group in ("", "None"):
        raise fail(f"the drop task of {name} has no subnets or no security group {name}-{task['security_group']}")
    sql = (PLATFORM / task["sql"]).read_text(encoding="utf-8")
    result = subprocess.run(["bash", str(ONE_OFF)], env=dict(env, REGION=c["region"], CLUSTER=name, SUBNETS=subnets,
                            SECURITY_GROUP=group, TASK_DEFINITION=f"{name}-{task['definition']}",
                            WAIT_MINUTES=str(c["database"]["one_off_wait_minutes"]),
                            OVERRIDES=drop_overrides(task["container"], sql)), check=False)
    if result.returncode != 0:
        raise fail(f"the drop task of {name} failed")


def snapshot_name(instance: str, commit: str, now: datetime.datetime) -> str:
    return f"{instance}{SNAPSHOT_MARK}{commit[:12]}-{now.strftime('%Y%m%d%H%M')}"


def expired(snapshots: list[dict], instance: str, now: datetime.datetime, retention_days: int, keep: int) -> list[str]:
    """The snapshots this step made for `instance` (by name) that go: all but the newest `keep`, and any older than the
    retention. Never another (one made by hand, the instance's -final), one being deleted (it is going) or one still
    being made (the next run takes it)."""
    limit = now - datetime.timedelta(days=retention_days)

    def made_at(each: dict) -> datetime.datetime:
        return datetime.datetime.fromisoformat(each["SnapshotCreateTime"]) if each.get("SnapshotCreateTime") else now

    own = sorted((each for each in snapshots if each["DBSnapshotIdentifier"].startswith(f"{instance}{SNAPSHOT_MARK}")
                  and each.get("Status") != "deleting"), key=made_at, reverse=True)
    return sorted(each["DBSnapshotIdentifier"] for index, each in enumerate(own)
                  if (index >= keep or made_at(each) < limit) and each.get("Status") != "creating")


def database_work(stack: dict, found: list[dict]) -> list[str]:
    """The plan's changes to the stack's database instance or to a one-off task that runs on it (the contract's
    `snapshot_before_apply.database_work`, an address with any index): only these are snapshotted first."""
    named = set(stack["snapshot_before_apply"]["database_work"])
    return sorted(change["address"] for change in found if re.sub(r"\[[^\]]*\]$", "", change["address"]) in named)


def snapshot(c: dict, stack: dict, commit: str | None, work: list[str]) -> None:
    """Root ADR-0633: first the snapshots this step made of the environment's own instance are held to the newest
    `keep` (none older than `retention_days`), one fewer when one is to be made, so their count is bounded whatever the
    rate of applies and a full quota never stops the deleting (W133, 2026-12-09: the step deleted only by age and only
    after a snapshot it could no longer make; one per release reached RDS's 100 within the week). Then, when the plan
    changes the instance or runs work on it (`work`), a manual snapshot, available before the apply goes on."""
    rule = stack["snapshot_before_apply"]
    instance = lakekeeper_environment(stack)["databases"]["instance"]["identifier"]
    now = datetime.datetime.now(datetime.timezone.utc)
    region = ["--region", c["region"]]
    listed = json.loads(aws("rds", "describe-db-snapshots", *region, "--db-instance-identifier", instance,
                            "--snapshot-type", "manual", "--query",
                            "DBSnapshots[].{DBSnapshotIdentifier: DBSnapshotIdentifier, SnapshotCreateTime: SnapshotCreateTime, Status: Status}",
                            "--output", "json"))
    gone = expired(listed, instance, now, rule["retention_days"], rule["keep"] - 1 if work else rule["keep"])
    for old in gone:
        aws("rds", "delete-db-snapshot", *region, "--db-snapshot-identifier", old)
        print(f"aws-stack: deleted snapshot {old}: beyond the newest {rule['keep']} or older than the retention", flush=True)
    # A snapshot being deleted still counts against the quota; the one made next must not meet a full one.
    for old in gone:
        aws("rds", "wait", "db-snapshot-deleted", *region, "--db-snapshot-identifier", old)
    if not work:
        print(f"aws-stack: no snapshot of {instance}: the plan neither changes it nor runs work on it", flush=True)
        return
    made = snapshot_name(instance, commit or "laptop", now)
    aws("rds", "create-db-snapshot", *region, "--db-instance-identifier", instance, "--db-snapshot-identifier", made,
        "--tags", f"Key=perfectory-platform/pre-apply,Value={commit or 'laptop'}")
    aws("rds", "wait", "db-snapshot-available", *region, "--db-snapshot-identifier", made)
    print(f"aws-stack: snapshot {made} of {instance} is available, before {', '.join(work)}", flush=True)


# --- the pull request and the alarm -----------------------------------------------------------------------

MARKER = "<!-- aws-plan -->"
# The workflow token's author: only its own comment is edited, never one someone else wrote with the marker.
BOT = "github-actions[bot]"


def plan_every_stack(commit: str) -> tuple[str, bool]:
    """Every AWS stack (`ci.stacks` and the CI identity's fixed layer) planned without the lock with the images of
    release `commit`: (the Markdown of their names, whether every plan succeeded)."""
    parts = [f"Images of `{commit[:12]}`, the newest release on main. Names only: the full plan is the laptop's "
             "(`docs/runbooks/aws-platform.md`).", ""]
    ok = True
    for name in [name for name, stack in stacks(contract()).items() if not stack.get("edge") and not stack.get("unplanned_by_ci")]:
        summary = work_root() / f"{name}.summary.md"
        summary.parent.mkdir(parents=True, exist_ok=True)
        summary.unlink(missing_ok=True)
        try:
            main(["plan", name, "--commit", commit, "--no-lock", "--summary", str(summary)])
        except SystemExit as stopped:
            print(stopped, file=sys.stderr, flush=True)
            ok = False
            parts.append(f"#### `{name}`: the plan failed (its errors are in the job's log)\n")
            continue
        parts.append(summary.read_text(encoding="utf-8"))
    return "\n".join(parts), ok


def task_roots() -> list[str]:
    """The OpenTofu roots no stack names: applied inside a task (infra/identity-zitadel, by the identity config task)
    or on the data host (infra/edge). No plan ever reads them, so their validation and tests run on every event."""
    named = {stack["dir"] for stack in stacks(contract()).values()}
    found = sorted({str(path.parent.relative_to(PLATFORM)).replace("\\", "/") for path in (PLATFORM / "infra").glob("*/*.tf")})
    return [directory for directory in found if directory not in named]


def validate_every_stack(edge_only: bool = False) -> bool:
    """`tofu validate` of every stack directory (or only the edge stacks') and every task root, with no backend and no
    credentials; then `tofu test` where a root has tests (tests/*.tftest.hcl, mocked providers): validate cannot
    evaluate what depends on a provider's answer (aws-apply 48532733225, W130c: "string" + "string" in a local of
    infra/identity-zitadel passed validate and failed in the task)."""
    ok = True
    chosen = [stack["dir"] for stack in stacks(contract()).values() if stack.get("edge") or not edge_only]
    for directory in dict.fromkeys([*chosen, *task_roots()]):
        env = dict(os.environ, TF_DATA_DIR=str(work_root() / "validate" / directory.replace("/", "-")), TF_INPUT="0",
                   TF_PLUGIN_CACHE_DIR=str(work_root() / "plugins"))
        pathlib.Path(env["TF_PLUGIN_CACHE_DIR"]).mkdir(parents=True, exist_ok=True)
        with open(os.devnull, "w", encoding="utf-8") as quiet:
            initialized = tofu(PLATFORM / directory, env, "init", "-no-color", "-input=false", "-backend=false",
                               "-lockfile=readonly", inputs=None, stdout=quiet) == 0
        valid = initialized and tofu(PLATFORM / directory, env, "validate", "-no-color", inputs=None) == 0
        print(f"aws-stack: {directory} {'is valid' if valid else 'is NOT valid'}", flush=True)
        if valid and any((PLATFORM / directory / "tests").glob("*.tftest.hcl")):
            valid = tofu(PLATFORM / directory, env, "test", "-no-color", inputs=None) == 0
            print(f"aws-stack: {directory}'s tests {'pass' if valid else 'FAIL'}", flush=True)
        ok = ok and valid
    return ok


def gh(*args: str, payload: dict | None = None) -> str:
    result = subprocess.run(["gh", "api", *args, *(["--input", "-"] if payload is not None else [])],
                            input=json.dumps(payload) if payload is not None else None,
                            capture_output=True, text=True, encoding="utf-8", check=False)
    if result.returncode != 0:
        raise fail(f"gh api {args[0]} failed: {redact(result.stderr).strip()[-400:]}")
    return result.stdout


def keep_the_comment(body: str) -> None:
    """One comment on the pull request, the newest plan's, the workflow's own: edited in place on every run."""
    event = json.loads(pathlib.Path(os.environ["GITHUB_EVENT_PATH"]).read_text(encoding="utf-8"))
    number, repository = event["pull_request"]["number"], os.environ["GITHUB_REPOSITORY"]
    found = gh(f"repos/{repository}/issues/{number}/comments", "--paginate",
               "--jq", f'.[] | select(.user.login == "{BOT}" and (.body | startswith("{MARKER}"))) | .id').split()
    text = {"body": f"{MARKER}\n### AWS plan (root ADR-0627)\n\n{body}"}
    if found:
        gh(f"repos/{repository}/issues/comments/{found[0]}", "--method", "PATCH", payload=text)
    else:
        gh(f"repos/{repository}/issues/{number}/comments", "--method", "POST", payload=text)


PLANNED_EVENTS = ("pull_request", "merge_group")


def pull_request(ref: str) -> int:
    """A pull request's plan, and the merge queue's of the same change on the main it merges into (W136, 2026-12-15: a
    pull request's plan is made on the main it was opened on, so #2368 and #2381 each held the CI apply role's policy
    under its limit and together broke main's apply for three days). Only the pull request keeps a comment."""
    event = os.environ.get("GITHUB_EVENT_NAME", "")
    if event not in PLANNED_EVENTS:
        print(f"aws-stack: {event or 'a run outside GitHub'} gets no plan role; validating every stack", flush=True)
        return 0 if validate_every_stack() else 1
    if not os.environ.get("AWS_ACCESS_KEY_ID"):
        raise fail("no plan role: a fork's pull request is not planned; a maintainer reopens it from a branch of this repository")
    body, ok = plan_every_stack(newest(ref))
    # The edge stacks are not planned on a pull request: their plan needs the edge tokens, which only main's
    # environment holds (root ADR-0637); they are validated, and the daily plan tells their drift.
    ok = validate_every_stack(edge_only=True) and ok
    if event == "pull_request":
        keep_the_comment(body)
    if os.environ.get("GITHUB_STEP_SUMMARY"):
        with open(os.environ["GITHUB_STEP_SUMMARY"], "a", encoding="utf-8") as handle:
            handle.write(body + "\n")
    return 0 if ok else 1


def notify(stack: str, commit: str, run_url: str) -> int:
    c = contract()
    topic = f"arn:aws:sns:{c['region']}:{c['account']['id']}:{c['alarms']['topic']}"
    message = {"version": "1.0", "source": "custom", "content": {
        "textType": "client-markdown",
        "title": f":rotating_light: AWS `{stack}`: the CI job failed",
        "description": f"`{stack}` at `{commit[:12]}` did not finish in CI. {run_url}",
    }}
    aws("sns", "publish", "--region", c["region"], "--topic-arn", topic, "--message", json.dumps(message))
    print(f"aws-stack: told the alarm topic that {stack} failed", flush=True)
    return 0


# --- the newest release ----------------------------------------------------------------------------------


def newest(ref: str) -> str:
    """The newest first-parent commit of `ref` whose release published its AWS image record."""
    module = release_images()
    images_contract = module.images_contract()
    commits = subprocess.run(["git", "-C", str(ROOT), "rev-list", "--first-parent", f"--max-count={SEARCH_DEPTH}", ref],
                             capture_output=True, text=True, check=True).stdout.split()
    for commit in commits:
        tag = images_contract["record_tag"].replace("<commit>", commit)
        try:
            module.registry_get(images_contract, f"manifests/{tag}", "application/vnd.oci.image.manifest.v1+json")
        except urllib.error.HTTPError as error:
            if error.code == 404:
                continue
            raise
        return commit
    raise fail(f"none of the last {SEARCH_DEPTH} commits of {ref} has a release with AWS images")


def carries(commit: str, ref: str, path: str) -> bool:
    """Whether `commit` holds the same `path` as `ref`."""
    diff = subprocess.run(["git", "-C", str(ROOT), "diff", "--quiet", commit, ref, "--", path], check=False)
    if diff.returncode not in (0, 1):
        raise fail(f"git could not compare {path} between {commit} and {ref}")
    return diff.returncode == 0


def target(ref: str, workflow: str) -> str | None:
    """The release this run of the apply workflow applies, or None (root ADR-0627 §5 and its 2026-12-02 W120 note)."""
    commit = newest(ref)
    if not carries(commit, ref, workflow):
        print(f"aws-apply: release {commit} predates this run's {workflow}, which changed after it: its jobs would run that "
              f"release's scripts under this workflow. The commit that changed the workflow has its own release, which "
              f"applies; nothing to apply", file=sys.stderr)
        return None
    print(f"aws-apply: applying {commit}", file=sys.stderr)
    return commit


def last_change(c: dict, stack: dict, commit: str) -> str:
    """The newest first-parent commit up to `commit` that changed the stack's own files (its directory and the front
    door's apply policy it reads)."""
    inputs = [(PLATFORM / stack["dir"]).relative_to(ROOT).as_posix(), (PLATFORM / c["ci"]["cloudflare"]["apply_policy"]).relative_to(ROOT).as_posix()]
    last = subprocess.run(["git", "-C", str(ROOT), "log", "--first-parent", "-1", "--format=%H", commit, "--", *inputs],
                          capture_output=True, text=True, check=False)
    if last.returncode != 0 or not last.stdout.strip():
        raise fail(f"git found no change to {', '.join(inputs)} up to {commit}")
    return last.stdout.strip()


def before_the_last_change(c: dict, stack: dict, commit: str) -> str:
    """The first parent of last_change: the stack as it was applied before that change. A change that came only
    through a contract is not found here; the self-check after the rollback then still fails and says so."""
    last = last_change(c, stack, commit)
    before = subprocess.run(["git", "-C", str(ROOT), "rev-parse", last + "^1"], capture_output=True, text=True, check=False)
    if before.returncode != 0:
        raise fail(f"{last} has no parent to roll back to")
    return before.stdout.strip()


def rollback(name: str, commit: str, to: str | None = None) -> int:
    """Apply stack `name` as it was last applied (`to`, the source_commit its state recorded before this run's apply),
    or, when the state recorded none, as it was before its last change up to `commit` (root ADR-0640 D4): the
    self-check after an apply of it found a stack the plan role can no longer plan, which would block every pull
    request's plan, the fix's included. The files the stack reads come from that commit (git archive); the stack's
    state is the same, and records that commit again."""
    c = contract()
    stack = stacks(c)[name]
    if stack["applied_by"] != "iam":
        raise fail(f"{name}: only a stack the IAM pipeline role applies is rolled back this way")
    before = to or before_the_last_change(c, stack, commit)
    tree = work_root() / "rollback" / before
    shutil.rmtree(tree, ignore_errors=True)
    tree.mkdir(parents=True)
    paths = [PLATFORM.relative_to(ROOT).as_posix() + part for part in ("/infra", "/config")]
    archive = subprocess.run(["git", "-C", str(ROOT), "archive", "--format=tar", before, "--", *paths], capture_output=True, check=False)
    if archive.returncode != 0:
        raise fail(f"git archive {before} failed: {redact(archive.stderr).strip()[-300:]}")
    with tarfile.open(fileobj=io.BytesIO(archive.stdout)) as taken:
        taken.extractall(tree, filter="data")
    print(f"aws-stack: rolling {name} back to {before}, {'as it was last applied' if to else 'before its last change'}", flush=True)
    recorded = os.environ.get(f"TF_VAR_{SOURCE_VARIABLE}")
    os.environ[f"TF_VAR_{SOURCE_VARIABLE}"] = before
    try:
        return main(["apply", name, "--tree", str(tree), "--rollback"])
    finally:
        shutil.rmtree(tree, ignore_errors=True)
        if recorded is None:
            os.environ.pop(f"TF_VAR_{SOURCE_VARIABLE}", None)
        else:
            os.environ[f"TF_VAR_{SOURCE_VARIABLE}"] = recorded


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n", 1)[0])
    sub = parser.add_subparsers(dest="command", required=True)
    for command in ("plan", "apply"):
        each = sub.add_parser(command)
        each.add_argument("stack")
        each.add_argument("--commit", help="the release commit whose images the stack runs (40 hex), or `newest`")
        each.add_argument("--runtime-commit", help="the release commit of the runtime image, for a rollback (aws-release-images.py)")
        each.add_argument("--ref", default="origin/main", help="for --commit newest: the branch to search")
        each.add_argument("--summary", help="append the plan's names to this Markdown file")
        each.add_argument("--no-lock", action="store_true", help="plan without taking the state's lock (read-only)")
        each.add_argument("--require-no-changes", action="store_true", help="exit 3 when the plan is not empty")
        each.add_argument("--github-output", action="store_true", help="write changes=true|false and changed=<addresses> to GITHUB_OUTPUT")
        each.add_argument("--tree", help=argparse.SUPPRESS)
        each.add_argument("--rollback", action="store_true", help=argparse.SUPPRESS)
    latest = sub.add_parser("newest")
    latest.add_argument("--ref", default="origin/main")
    chosen = sub.add_parser("target")
    chosen.add_argument("--ref", default="HEAD", help="the commit whose workflow is running")
    chosen.add_argument("--workflow", required=True, help="the running workflow's path")
    pr = sub.add_parser("pull-request")
    pr.add_argument("--ref", default="origin/main")
    check = sub.add_parser("check-plans", help="plan every AWS stack without the lock (the self-check after an apply of infra/aws-ci)")
    check.add_argument("--commit", required=True, help="the release whose images the stacks run (40 hex), or `newest`: "
                       "the newest release of HEAD, as a pull request's plan has")
    check.add_argument("--summary", help="append the plans' names to this Markdown file")
    back = sub.add_parser("rollback", help="apply a stack as it was before its last change (root ADR-0640 D4)")
    back.add_argument("stack")
    back.add_argument("--commit", required=True, help="the commit whose infra/aws-ci was applied")
    back.add_argument("--to", help="the source_commit the stack's state recorded before that apply (the ci job's output previous)")
    alarm = sub.add_parser("notify")
    alarm.add_argument("stack")
    alarm.add_argument("--commit", required=True)
    alarm.add_argument("--run", required=True, help="the run's address")
    arguments = parser.parse_args(argv)
    if arguments.command == "newest":
        print(newest(arguments.ref))
        return 0
    if arguments.command == "target":
        commit = target(arguments.ref, arguments.workflow)
        if commit:
            print(commit)
        return 0
    if arguments.command == "pull-request":
        return pull_request(arguments.ref)
    if arguments.command == "check-plans":
        body, ok = plan_every_stack(newest("HEAD") if arguments.commit == "newest" else arguments.commit)
        if arguments.summary:
            with open(arguments.summary, "a", encoding="utf-8") as handle:
                handle.write(f"### The plan role plans every stack (root ADR-0640 D4)\n\n{body}\n")
        print(f"aws-stack: {'every stack plans' if ok else 'a stack does NOT plan'} as this role", flush=True)
        return 0 if ok else 1
    if arguments.command == "rollback":
        return rollback(arguments.stack, arguments.commit, arguments.to or None)
    if arguments.command == "notify":
        return notify(arguments.stack, arguments.commit, arguments.run)
    if arguments.command == "apply" and arguments.no_lock:
        raise fail("an apply takes the lock")
    return run(arguments)


if __name__ == "__main__":
    sys.exit(main())
