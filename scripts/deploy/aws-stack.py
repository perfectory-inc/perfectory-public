#!/usr/bin/env python3
"""Plan or apply one AWS stack of the platform account, the one way CI and the laptop both do.

    aws-stack.py plan  <stack> [--commit <sha>] [--no-lock] [--summary <file.md>] [--require-no-changes]
                       [--github-output]
    aws-stack.py apply <stack> [--commit <sha>] [--summary <file.md>]
    aws-stack.py deploy <stack> --commit <sha> [--summary <file.md>] [--github-output]
    aws-stack.py current
    aws-stack.py presubmit
    aws-stack.py notify <stack> --commit <sha> --run <url>

<stack> is a name of config/aws-platform.contract.json `ci.stacks`, or of `ci.cloudflare.stacks` (the edge
stacks). The stack's variables (its `variables`) are
produced here, never typed: the budget's addresses, the VPC's block and the alarm channel's ids are read back
from AWS, the images are the ones this checkout names (scripts/deploy/images.py: a tag is the hash of what the image
is made of), and a Lakekeeper stack's environment is the contract's. A variable already in the environment (TF_VAR_<name>) is
left to OpenTofu: the first apply of an account, before there is anything to read back.

What reaches the terminal (in CI, a public log): the plan as resource addresses, actions and the NAMES of the
attributes that change, never a value; the apply's progress lines, without its outputs. OpenTofu's own plan
text, the variables file and the plan file stay in the work directory, and the last two are removed at the
end. In GitHub Actions each value read back is masked before anything else runs.

Every plan is validated before anything is printed or applied, the same in a pull request's plan and an apply's (W131):
each document and setting it carries is held under its size limit (oversized, contract ci.size_limits) and checked by IAM's own validator, Access
Analyzer ValidatePolicy, which stops the plan on an ERROR finding (invalid); and no delete may take what a resource the plan
keeps still holds while it runs (still_held), which no plan can order and the API refuses; and none may take a service
that runs, a database under its deletion protection, or a role made again under its name at another address (taken_down).
A plan that would create a resource another AWS stack's state already holds is refused (held_elsewhere): the resource
exists, and its declaration moved without its state (`tofu state mv` between the two states comes first).
`--no-lock` (a pull request's plan): the plan role reads the state and writes nothing, not even the lock.
`--from-copy` (a worker branch's plan, with `--no-lock`): the state is downloaded once and planned as it stands, without
asking AWS for each resource again. What was changed by hand shows in main's own plans, which ask.
`--require-no-changes`: exit 3 when the plan is not empty (CI's check of the stack only SSO applies).
A change to a stack only SSO applies: once its branch's CI is green but for that difference, SSO applies it from the
branch's commit and the branch lands at once, since every other branch's plan fails here until main has it (12-21).
A password change lands only while main's last release is green: an apply that stops between the bootstrap and the
services leaves the database on the new password and the running tasks on the old (12-21).
`--github-output`: write `changes=true|false` and `changed=<JSON list of the addresses that change>` to GITHUB_OUTPUT
(the Lakekeeper canary runs only before a prod apply that changes terraform_data.canary_inputs).
A stack is retired with OpenTofu's own blocks: `removed` (lifecycle destroy = false for what another stack adopts) and
deleting the resources it destroys, applied like any change; a stack whose state is empty leaves the contract.
A stack with `snapshot_before_apply` (Lakekeeper prod): a plan that changes the environment's own database instance or
runs work on it (`database_work`) is applied only after a manual RDS snapshot of that instance has become available, so
a bad migration rolls back from it; before anything else the snapshots this step made are held to the newest `keep`,
none older than `retention_days`.
`deploy` (aws-apply.yml): what the run's event asks of the stack. A push plans it only when its inputs changed and applies
the plan; a dispatch and the daily run apply it whole. The daily run only plans an edge stack, and fails on drift, and the
stack only SSO applies is planned on every run.
`current` (every job of a release that changes something): refuse a run started again once main had a newer one. GitHub
keeps an old run's button, and its checkout and images are as old (2026-12-21: identity went back to a five-connection
pool).
`presubmit` (ci.yml's infra-plan job): on a push to a worker branch (refs/heads/w/*) or the launch gate's merge-queue
group (refs/heads/gh-readonly-queue/main/*), plan every stack
of `ci.stacks` without the lock, with the images the branch names, and validate the edge stacks; the plans' names go
to the job's summary. On any other event (the nightly run), where no plan role is given, validate every stack
without credentials.
`notify` (a release's job that failed): one custom notification to the platform's alarm topic, which
AWS Chatbot carries to Slack. It names the stack, the commit and the run, nothing else (the topic's rule).
Credentials are the caller's: in CI the role the workflow assumed, on the laptop AWS_PROFILE. `tofu` is the
version contract's (on PATH, or TOFU). `current` asks `gh` for main's release runs (GH_TOKEN).

An edge stack is the same with three differences. Its state is in the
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
import functools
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
import tempfile
from typing import Callable

# The shared redaction of what a subprocess printed (orchestration/redaction/redact.py, W130).
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[2] / "platforms/foundation-platform/orchestration/redaction"))
from redact import redact  # noqa: E402
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import images  # noqa: E402
from inputs import files_digest, files_under  # noqa: E402
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[1] / "ci"))
import release_before  # noqa: E402

ROOT = pathlib.Path(__file__).resolve().parents[2]
PLATFORM = ROOT / "platforms" / "foundation-platform"
CONTRACT = PLATFORM / "config" / "aws-platform.contract.json"
RELEASE_WORKFLOW = ".github/workflows/release.yml"
# A manual snapshot this script made before an apply: <instance>-pre-apply-<commit 12>-<UTC yyyymmddhhmm>.
SNAPSHOT_MARK = "-pre-apply-"
# An edge stack's credentials: the environment secrets of GitHub environment cloudflare-prod.
EDGE_SECRETS = ("CLOUDFLARE_API_TOKEN", "CLOUDFLARE_ACCOUNT_ID", "PERFECTORY_CI_TOFU_STATE_TOKEN_ID",
                "PERFECTORY_CI_TOFU_STATE_TOKEN")
# Who applies a stack in CI: `ci` the apply role, `iam` the IAM pipeline role (infra/aws-ci). `sso` is the
# laptop's only (infra/aws-ci-root, infra/aws-mail-root, infra/cloudflare-tokens).
APPLIED_IN_CI = ("ci", "iam")
# OpenTofu names a lock's holder `<user>@<hostname>`; a GitHub-hosted runner's user is `runner`.
LOCK_INFO = re.compile(r"Lock Info:\s*\n\s*ID:\s+(\S+).*?\n\s*Who:\s+([^@\s]+)@(\S+)", re.DOTALL)


def contract() -> dict:
    return json.loads(CONTRACT.read_text(encoding="utf-8"))


def stacks(c: dict) -> dict[str, dict]:
    """Every stack this script plans or applies: the AWS stacks (`ci.stacks`), the CI identity's fixed layer
    (`ci.root`, ci-root: only the SSO profile applies it) and the edge stacks (`ci.cloudflare.stacks`,
    marked `edge`), which CI applies with the role perfectory-ci-cloudflare."""
    root = {"ci-root": {"dir": c["ci"]["root"]["dir"], "applied_by": "sso", "variables": []},
            # The SES SMTP user's key (contract identity.smtp, W130c): SSO only, its state encrypted with a key only
            # the SSO roles use; no CI job plans it.
            "mail-root": {"dir": c["identity"]["smtp"]["dir"], "applied_by": "sso", "variables": [], "unplanned_by_ci": True},
            # The account's Cloudflare tokens (contract ci.cloudflare.tokens_reason): the same, its state holds them.
            "cloudflare-tokens": {"dir": c["ci"]["cloudflare"]["tokens"]["dir"], "applied_by": "sso", "variables": [],
                                  "unplanned_by_ci": True}}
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


RELEASE_VARIABLES = frozenset(images.VARIABLES)
# code_location_image is a Lakekeeper stack's name for one of them.
IMAGE_OF = {**images.VARIABLES, "code_location_image": images.VARIABLES["dagster_image"]}
# The newest commit of the release that changed the AI node's files (infra/aws ai-node.tf's association).
COMMIT_VARIABLE = "ai_node_commit"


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
            raise fail(f"no alarm channel {chatbot['configuration_name']}; connect Slack first")
        mask([named[0][field]])
        return named[0][field]
    return read


def environment(_: dict, stack: dict) -> str:
    return stack["environment"]


def edge_secret(name: str) -> str:
    value = os.environ.get(name, "")
    if not value:
        raise fail(f"no {name}: the edge stacks run with the secrets of GitHub environment cloudflare-prod "
                   f"({', '.join(EDGE_SECRETS)})")
    return value


def account_id(_: dict, __: dict) -> str:
    value = edge_secret("CLOUDFLARE_ACCOUNT_ID")
    mask([value])
    return value


def slack_webhook_url(_: dict, __: dict) -> str:
    value = edge_secret("PERFECTORY_CI_EDGE_SLACK_WEBHOOK")
    mask([value])
    return value


def state_kms_key_id(c: dict, _: dict) -> str:
    return c["ci"]["cloudflare"]["state_key_alias"]


def state_kms_region(c: dict, _: dict) -> str:
    return c["region"]


# A stack records the commit it was applied from, so no run applies an older one over it. The IAM pipeline's: the newest
# change to its files up to the checkout's HEAD (main, never the release; W133, 2026-12-09: aws-apply applied its
# release's infra/aws-ci, older than #2104's, which the coordinator had applied, and every plan failed). A stack that
# runs a release: that release (variables), its files and its images together (2026-12-21: a rerun of an old aws-apply
# run applied its old release, and identity went back to a five-connection pool).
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
               "apply the stack from a commit of main and the next run compares again")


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


# --- what a stack reads: a release's run plans a stack only when one of them changed (contract ci.stack_inputs) ---

# A local that is a path under the stack (`x = "${path.module}/..."`), written out where it is used.
PATH_LOCAL = re.compile(r'^\s*(\w+)\s*=\s*"\$\{path\.module\}/([^"$]*)"\s*$', re.MULTILINE)
MODULE_PATH = re.compile(r'"\$\{path\.module\}/([^"]*)"')
# A local holding the platform contract, whose top-level keys the stack reads (`local.<it>.<key>`).
CONTRACT_LOCAL = re.compile(r'^\s*(\w+)\s*=\s*jsondecode\(file\("\$\{path\.module\}/[^"]*/aws-platform\.contract\.json"\)\)',
                            re.MULTILINE)
INPUTS_RECORD, INPUTS_RECORD_ENV = "inputs.sha256", "INPUTS_RECORD"


def posix(path: pathlib.Path | str) -> str:
    return pathlib.Path(os.path.normpath(path)).relative_to(ROOT).as_posix()


def stack_reads(c: dict, name: str, stack: dict) -> tuple[set[str], set[str] | None, set[str]]:
    """What stack `name`'s plan reads, besides its variables: (repository paths, globs among them; the platform
    contract's top-level keys it reads, None for all of it; the paths its .tf files build at plan time and leave its
    directory with no declaration in ci.stack_inputs.dynamic, which a test holds empty). Its directory counts whole."""
    declared = c["ci"]["stack_inputs"]["dynamic"].get(name, {})
    base = PLATFORM / stack["dir"]
    paths, keys, undeclared = {posix(base), *c["ci"]["stack_inputs"]["shared"]}, set(), set()
    by_directory: dict[pathlib.Path, list[str]] = {}
    for tf in (ROOT / each for each in files_under(posix(base), ROOT) if each.endswith(".tf")):
        by_directory.setdefault(tf.parent, []).append(tf.read_text(encoding="utf-8"))
    for directory, texts in by_directory.items():
        path_locals = {local: value for text in texts for local, value in PATH_LOCAL.findall(text)}
        holders = {local for text in texts for local in CONTRACT_LOCAL.findall(text)}
        for text in texts:
            text = PATH_LOCAL.sub("", text)
            for local, value in path_locals.items():
                text = text.replace("${local.%s}" % local, "${path.module}/" + value)
                # A bare use reads the file it names, or (a fileset's base) what the call builds below it.
                bare = value if (directory / value).is_file() else value + "/${…}"
                text = re.sub(rf"\blocal\.{local}\b", '"${path.module}/%s"' % bare, text)
            for written in MODULE_PATH.findall(text):
                literal = written.split("${", 1)[0]
                target = os.path.normpath(directory / literal)
                if "${" not in written:
                    paths.add(posix(target))
                elif not (target + os.sep).startswith(str(base) + os.sep):
                    for each in declared.get(written, [None]):
                        if each is None:
                            undeclared.add(written)
                        else:
                            paths |= set(declared_paths(each))
            for holder in holders:
                for use in re.finditer(rf"\blocal\.{holder}\b(\.(\w+))?", text):
                    if use.group(2) is None:
                        keys = None
                    elif keys is not None:
                        keys.add(use.group(2))
    if keys is not None:
        paths.discard(posix(PLATFORM / "config" / CONTRACT.name))
    return paths, keys, undeclared


def declared_paths(entry: str) -> list[str]:
    """A path or glob from the platform, or `<file>#<dotted key>` naming a list (or one) of repository paths there."""
    if "#" not in entry:
        return [posix(PLATFORM / entry)]
    file, pointer = entry.split("#", 1)
    value = json.loads((PLATFORM / file).read_text(encoding="utf-8"))
    for key in pointer.split("."):
        value = value[key]
    return [value] if isinstance(value, str) else list(value)


def inputs_digest(c: dict, name: str, stack: dict, values: dict | None) -> dict[str, str] | None:
    """{files, variables}: the digest of what stack `name` reads, and of its variables but source_commit (a release
    names itself there; its files and images are counted) with the records of the stacks it reads what they make
    (ci.stack_inputs.after); None when a path it builds is undeclared or it is planned on every run (always)."""
    paths, keys, undeclared = stack_reads(c, name, stack)
    if undeclared or name in c["ci"]["stack_inputs"]["always"]:
        return None
    read = {"files": files_digest(paths),
            "contract": json.dumps(c if keys is None else {key: c[key] for key in sorted(keys) if key in c}, sort_keys=True)}
    digest = {"files": hashlib.sha256(json.dumps(read, sort_keys=True).encode()).hexdigest()}
    if values is not None:
        after = {other: inputs_record(c, other, stacks(c)[other]) for other in c["ci"]["stack_inputs"]["after"].get(name, [])}
        if None in after.values():
            return None
        digest["variables"] = hashlib.sha256(json.dumps({"values": {k: v for k, v in values.items() if k != SOURCE_VARIABLE},
                                                         "after": after}, sort_keys=True).encode()).hexdigest()
    return digest


def record_place(c: dict, name: str, stack: dict) -> tuple[str, str, dict] | None:
    """(bucket, key, the AWS CLI's extra arguments and environment) of the stack's inputs record: beside its state, in
    the directory of its state key, which the role that applies the stack already writes. None for a stack only SSO
    applies: no CI run skips it."""
    if stack.get("edge"):
        account, key_id = edge_secret("CLOUDFLARE_ACCOUNT_ID"), edge_secret("PERFECTORY_CI_TOFU_STATE_TOKEN_ID")
        secret = hashlib.sha256(edge_secret("PERFECTORY_CI_TOFU_STATE_TOKEN").encode()).hexdigest()
        mask([account, key_id, secret])
        return (c["ci"]["cloudflare"]["state_bucket"], f"{state_directory(stack['state_key'])}/{INPUTS_RECORD}",
                {"args": ["--endpoint-url", f"https://{account}.r2.cloudflarestorage.com"],
                 "env": {"AWS_ACCESS_KEY_ID": key_id, "AWS_SECRET_ACCESS_KEY": secret, "AWS_REGION": "auto"}})
    if name not in c["ci"]["stacks"]:
        return None
    return c["state"]["bucket"], f"{state_directory(state_key(c, name, stack))}/{INPUTS_RECORD}", {"args": [], "env": {}}


def state_key(c: dict, name: str, stack: dict) -> str:
    """The key of an AWS stack's state in the state bucket."""
    if stack.get("environment"):
        return json.loads((PLATFORM / "config" / f"lakekeeper-{stack['environment']}.contract.json").read_text(encoding="utf-8"))["state_key"]
    if name == "ci-root":
        return c["ci"]["root"]["state_key"]
    if stack.get("state_key"):
        return stack["state_key"]
    return c["ci"]["state_key"] if stack["applied_by"] == "iam" else c["state"]["key"]


def state_copy(c: dict, name: str, stack: dict, work: pathlib.Path) -> pathlib.Path:
    """The stack's state downloaded once, for a plan made from the copy: every tofu command over the S3 backend downloads
    it again (init and plan each), and what leaves S3 for a runner outside AWS is paid by the byte."""
    directory = work / "state"
    shutil.rmtree(directory, ignore_errors=True)
    directory.mkdir()
    directory.chmod(0o700)
    path = directory / "terraform.tfstate"
    aws("s3api", "get-object", "--bucket", c["state"]["bucket"], "--key", state_key(c, name, stack), str(path))
    print(f"aws-stack: {name}: downloaded its state once, {path.stat().st_size // 1024} KiB", flush=True)
    return path


def state_directory(key: str) -> str:
    return key.rsplit("/", 1)[0]


def inputs_record(c: dict, name: str, stack: dict, body: str | None = None) -> str | None:
    """Read the stack's inputs record (None when there is none or it cannot be read: the stack is then planned), or
    write `body` to it (a failure is said and costs only the next run's plan). Only main's apply and plan workflows keep
    it (their env INPUTS_RECORD): a laptop's run or a test neither reads nor writes it.
    shortcut: a laptop apply of a stack CI applies leaves its record as it was; CI alone applies those stacks."""
    place = record_place(c, name, stack) if os.environ.get(INPUTS_RECORD_ENV) == "1" else None
    if place is None:
        return None
    bucket, key, extra = place
    # The edge record is R2's: its key pair alone, never the role's session.
    env = {k: v for k, v in os.environ.items() if not (extra["env"] and k.startswith("AWS_"))} | extra["env"]
    target = work_root() / f"{name}.{INPUTS_RECORD}"
    target.parent.mkdir(parents=True, exist_ok=True)
    if body is None:
        command = ["aws", "s3api", "get-object", "--bucket", bucket, "--key", key, str(target), *extra["args"]]
    else:
        target.write_text(body, encoding="utf-8")
        command = ["aws", "s3api", "put-object", "--bucket", bucket, "--key", key, "--body", str(target), *extra["args"]]
    result = subprocess.run(command, capture_output=True, text=True, encoding="utf-8", check=False, env=env)
    try:
        if result.returncode != 0:
            if body is not None:
                print(f"aws-stack: could not keep {name}'s inputs record: {redact(result.stderr).strip()[-300:]}; the next "
                      "run plans it", flush=True)
            return None
        return target.read_text(encoding="utf-8").strip() if body is None else body
    finally:
        target.unlink(missing_ok=True)


# What names a resource to AWS, by the attribute its type has.
NAMING = ("name", "bucket", "identifier", "family", "function_name")


def named(address: str, attributes: dict | None) -> tuple[str, str] | None:
    """(the resource's address without its instance key, its name to AWS), or None for one without a known name."""
    name = next((str(attributes[key]) for key in NAMING if attributes.get(key)), None) if attributes else None
    return (address.split("[")[0], name) if name else None


def held_elsewhere(c: dict, name: str, stack: dict, plan: dict) -> list[str]:
    """The resources the plan would create that another AWS stack's state holds (the same address and the same name: two
    stacks may each have an aws_security_group.database of their own), as `<address> in <state key>`. Every state of the
    bucket is read, a retired stack's too: the revert of a split leaves its state behind."""
    creates = {named(each["address"], each["change"].get("after")) for each in plan.get("resource_changes", [])
               if each["change"]["actions"] == ["create"]} - {None}
    if stack.get("edge") or not creates or stack.get("unplanned_by_ci"):
        return []
    bucket, own = c["state"]["bucket"], state_key(c, name, stack)
    found, read = [], {}
    for key in json.loads(aws("s3api", "list-objects-v2", "--bucket", bucket, "--query", "Contents[].Key")):
        if not key.endswith(".tfstate") or key == own:
            continue
        with tempfile.TemporaryDirectory() as directory:
            path = pathlib.Path(directory) / "state"
            aws("s3api", "get-object", "--bucket", bucket, "--key", key, str(path))
            read[key] = path.stat().st_size
            state = json.loads(path.read_text(encoding="utf-8"))
        there = {named(".".join(filter(None, (each.get("module"), each["type"], each["name"]))), instance.get("attributes"))
                 for each in state.get("resources", []) if each["mode"] == "managed" for instance in each["instances"]}
        found += [f"{address} in {key}" for address, _ in sorted(creates & there)]
    print(f"aws-stack: read the other stacks' states for {len(creates)} new resources of {name}, in KiB: "
          f"{ {key: size // 1024 for key, size in read.items()} }", flush=True)  # each read leaves AWS, and is billed
    return found


PRODUCERS: dict[str, Callable[[dict, dict], object]] = {
    SOURCE_VARIABLE: source_commit,
    "budget_alert_emails": budget_alert_emails,
    "vpc_cidr": vpc_cidr,
    "slack_team_id": slack("SlackTeamId"),
    "slack_channel_id": slack("SlackChannelId"),
    "environment": environment,
    "account_id": account_id,
    "slack_webhook_url": slack_webhook_url,
    "state_kms_key_id": state_kms_key_id,
    "state_kms_region": state_kms_region,
}


def node_commit(c: dict, commit: str) -> str:
    """The newest commit up to `commit` that changed what the AI node's document checks out (ci.ai_node.sparse): the
    association changes, and runs at once, only when the node's files do."""
    paths = [path.rstrip("/") for path in c["ci"]["ai_node"]["sparse"]]
    found = subprocess.run(["git", "-C", str(ROOT), "log", "-1", "--format=%H", commit, "--", *paths],
                           capture_output=True, text=True, check=False).stdout.strip()
    if not re.fullmatch(r"[0-9a-f]{40}", found):
        raise fail(f"no commit up to {commit} changed the AI node's files {paths}")
    return found


def variables(c: dict, stack: dict, commit: str | None) -> dict[str, object]:
    wanted = [name for name in stack["variables"] if f"TF_VAR_{name}" not in os.environ]
    values: dict[str, object] = {}
    if RELEASE_VARIABLES & set(wanted) or "code_location_image" in wanted:
        release = images.variables()
        values |= {name: release[name] for name in wanted if name in RELEASE_VARIABLES}
        if "code_location_image" in wanted:
            values["code_location_image"] = release["dagster_image"]
    if "service_images" in wanted:
        values["service_images"] = images.digests()
    if SOURCE_VARIABLE in wanted and RELEASE_VARIABLES & set(stack["variables"]):
        if not commit:
            raise fail("this stack records the release it runs: give --commit")
        values[SOURCE_VARIABLE] = commit
    # The AI node's association runs the playbook of this commit (infra/aws ai-node.tf).
    if COMMIT_VARIABLE in wanted:
        if not commit:
            raise fail("this stack runs the release's commit: give --commit")
        values[COMMIT_VARIABLE] = node_commit(c, commit)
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


# The size limits of what the stacks carry, and the share a plan may fill: contract ci.size_limits.
def policy_size(document: str, iam: bool) -> int:
    """The size a service counts: IAM's characters without white space outside the strings, or the bytes as sent."""
    return len(json.dumps(json.loads(document), separators=(",", ":"))) if iam else len(document.encode("utf-8"))


def carried(value: object, counted: str) -> list[tuple[str, int]]:
    """(where within the attribute, its size) of a carried value, as its service counts it (ci.size_limits counted)."""
    if counted in ("iam", "bytes"):
        return [("", policy_size(value, counted == "iam"))] if isinstance(value, str) and value else []
    if counted == "variables":
        variables = (value[0] or {}).get("variables") or {} if isinstance(value, list) and value else {}
        return [("", sum(len(str(key).encode("utf-8")) + len(str(each).encode("utf-8")) for key, each in variables.items()))]
    return [(f" {binding.get('name')}", len((binding.get("text") or json.dumps(binding.get("json") or "")).encode("utf-8")))
            for binding in value or [] if isinstance(binding, dict)]


def oversized(plan: dict, limits: dict) -> list[str]:
    """Each carried value the plan leaves above its margin (the carrier's, else the table's) of its limit (a role's inline policies all told), by
    address and size, never its content. A value the plan cannot know before the apply is not measured."""
    found, per = [], {}
    for change in plan.get("resource_changes", []):
        after = change["change"].get("after")
        kind = change.get("type") or change["address"].split(".")[0]
        carrier = limits["carriers"].get(kind)
        if not after or not carrier:
            continue
        for where, size in carried(after.get(carrier["attribute"]), carrier["counted"]):
            if "per" in carrier:
                per.setdefault((kind, after.get(carrier["per"]) or change["address"]), []).append((change["address"], size))
            elif size > carrier["limit"] * carrier.get("margin", limits["margin"]):
                found.append(f"{change['address']} {carrier['attribute']}{where}: {size} of {carrier['limit']}")
    for (kind, owner), sizes in sorted(per.items()):
        carrier, size = limits["carriers"][kind], sum(each for _, each in sizes)
        if size > carrier["limit"] * carrier.get("margin", limits["margin"]):
            found.append(f"{carrier['per']} {owner}'s {kind} ({', '.join(address for address, _ in sizes)}): {size} of {carrier['limit']}")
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


def over_attached(plan: dict) -> list[str]:
    """Each role the plan would leave holding more managed policies than IAM lets a role hold: the account's own quota
    (GetAccountSummary AttachedPoliciesPerRoleQuota: 10 unless raised, at most 20,
    https://docs.aws.amazon.com/IAM/latest/UserGuide/reference_iam-quotas.html), counting what the role holds now,
    whichever stack attached it, less what the plan detaches, with what it attaches. A size check cannot see this: the
    CI apply role's policies were split to stay under their size, until no slot was left (2026-12-20). Asked only of a
    plan that attaches a policy; a role the plan makes holds nothing yet."""
    made: dict[str, set[str]] = {}
    gone: dict[str, set[str]] = {}
    for change in plan.get("resource_changes", []):
        if change.get("type") != "aws_iam_role_policy_attachment":
            continue
        actions, before, after = change["change"]["actions"], change["change"].get("before") or {}, change["change"].get("after") or {}
        if "delete" in actions and before.get("role"):
            gone.setdefault(before["role"], set()).add(before.get("policy_arn"))
        if "create" in actions and after.get("role"):
            made.setdefault(after["role"], set()).add(after.get("policy_arn") or change["address"])
    if not made:
        return []
    quota = json.loads(aws("iam", "get-account-summary"))["SummaryMap"]["AttachedPoliciesPerRoleQuota"]
    new_roles = {(change["change"].get("after") or {}).get("name") for change in plan.get("resource_changes", [])
                 if change.get("type") == "aws_iam_role" and change["change"]["actions"] == ["create"]}
    found = []
    for role, attached in sorted(made.items()):
        held = set() if role in new_roles else {policy["PolicyArn"] for policy in json.loads(
            aws("iam", "list-attached-role-policies", "--role-name", role))["AttachedPolicies"]}
        count = len((held - gone.get(role, set())) | attached)
        if count > quota:
            found.append(f"role {role}: {count} managed policies of the account's {quota}")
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


def taken_down(plan: dict) -> list[str]:
    """Each delete (or replace) of what production stands on, by address: an ECS service with tasks, a resource under its
    own deletion protection, and a role the same plan makes again at another address, which is a declaration moved
    without its `moved` block (the revert of a move is one). `prevent_destroy` cannot say this: it leaves with the
    block that carries it. A service retires in two changes: scaled to none, then deleted. A count or a protection the
    plan does not say counts as there."""
    every = plan.get("resource_changes", [])
    made = {(change["change"].get("after") or {}).get("name"): change["address"] for change in every
            if change.get("type") == "aws_iam_role" and "create" in change["change"]["actions"]}
    found = []
    for change in every:
        before, address = change["change"].get("before") or {}, change["address"]
        if "delete" not in change["change"]["actions"]:
            continue
        if change.get("type") == "aws_ecs_service" and before.get("desired_count") != 0:
            found.append(f"{address} runs {before.get('desired_count')} task(s)")
        elif "deletion_protection" in before and before["deletion_protection"] not in (False, "INACTIVE"):
            found.append(f"{address} is protected from deletion")
        elif change.get("type") == "aws_iam_role" and made.get(before.get("name"), address) != address:
            found.append(f"{address} is made again as {made[before['name']]}")
    return found


def put_back(plan: dict) -> list[str]:
    """Each ECS service that runs another definition than its last apply left it on, by address: service_back.py put it
    back, or ECS did when the new one did not start."""
    return [each["address"] for each in plan.get("resource_drift", []) if each["type"] == "aws_ecs_service"
            and (each["change"]["before"] or {}).get("task_definition") != (each["change"]["after"] or {}).get("task_definition")]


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
    form check, the no-backend validation and its mocked tests (validate_every_stack), which read no state. test_aws_stack_script
    enumerates every call."""
    words = command.split()
    if inputs is None:
        if not (words in (["fmt"], ["validate"], ["test"]) or (words == ["init"] and "-backend=false" in args)):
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
        raise fail(f"{arguments.stack} is applied only with the SSO profile; CI plans it")
    account_is_the_contract_s(c)
    commit = arguments.commit

    work = work_root() / arguments.stack
    work.mkdir(parents=True, exist_ok=True)
    # APPLY_BEGAN: what infra/aws identity.tf gives service_back.py.
    env = dict(os.environ, TF_DATA_DIR=str(work / "data"), TF_IN_AUTOMATION="1", TF_INPUT="0",
               TF_PLUGIN_CACHE_DIR=str(work_root() / "plugins"),
               APPLY_BEGAN=datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"))
    pathlib.Path(env["TF_PLUGIN_CACHE_DIR"]).mkdir(parents=True, exist_ok=True)
    # A rollback applies the stack as an earlier commit had it (`--tree`, the files `rollback` took from that commit).
    stack_dir = (pathlib.Path(arguments.tree) if arguments.tree else ROOT) / PLATFORM.relative_to(ROOT) / stack["dir"]
    inputs, plan_file, backend = work / "inputs.tfvars.json", work / "plan", work / "backend.hcl"
    override = stack_dir / "state_copy_override.tf.json"
    try:
        values = variables(c, stack, commit)
        if arguments.command == "apply":
            unknown = images.lacking(sorted({IMAGE_OF[name] for name in IMAGE_OF.keys() & values.keys()} | {*values.get("service_images", ())}))
            if unknown:
                raise fail(f"the registry holds no {', '.join(map(images.reference, unknown))}, so {arguments.stack} stays as it is. "
                           "Either their release has not pushed them, or this checkout is not the one it built from")
        inputs.write_text(json.dumps(values), encoding="utf-8")
        inputs.chmod(0o600)
        digest = None if arguments.rollback or arguments.tree else inputs_digest(c, arguments.stack, stack, values)
        record = json.dumps(digest, sort_keys=True) if digest else None
        if arguments.skip_unchanged and record and inputs_record(c, arguments.stack, stack) == record:
            said = f"#### `{arguments.stack}`: its inputs are those of its last apply (contract ci.stack_inputs), not planned"
            print(said, flush=True)
            if arguments.summary:
                with open(arguments.summary, "a", encoding="utf-8") as handle:
                    handle.write(said + "\n")
            if arguments.github_output:
                with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as handle:
                    handle.write("changes=false\nchanged=[]\n")
            return 0
        if arguments.from_copy:
            local = {"path": str(state_copy(c, arguments.stack, stack, work))}
            override.write_text(json.dumps({"terraform": {"backend": {"local": local}}}), encoding="utf-8")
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
        lock = [*(["-lock=false"] if arguments.no_lock else []), *(["-refresh=false"] if arguments.from_copy else [])]
        plan_command = tofu_args("plan", "-no-color", "-input=false", "-detailed-exitcode", *lock,
                                 f"-out={plan_file}", inputs=inputs)
        planned, errors = tofu_plan(stack_dir, env, work, plan_command)
        held = stale_lock(errors) if planned not in (0, 2) and stack.get("edge") else None
        if held:
            if tofu(stack_dir, env, "force-unlock", "-force", held, inputs=inputs) != 0:
                raise fail(f"could not release the state lock {held} of {arguments.stack}")
            print(f"aws-stack: {arguments.stack}: released the state lock {held}, held by a runner of a finished run "
                  f"of {RELEASE_WORKFLOW} (W119)", flush=True)
            planned, errors = tofu_plan(stack_dir, env, work, plan_command)
        killed(planned, f"tofu plan of {arguments.stack}")
        if planned not in (0, 2):
            raise fail(f"tofu plan of {arguments.stack} failed (its errors are above)")
        shown = subprocess.run(tofu_args("show", "-json", str(plan_file), inputs=inputs), cwd=stack_dir,
                               env=env, capture_output=True, text=True, encoding="utf-8", check=False)
        if shown.returncode != 0:
            raise fail(f"tofu show of {arguments.stack}'s plan failed: {redact(shown.stderr).strip()}")
        plan = json.loads(shown.stdout)
        too_big = oversized(plan, c["ci"]["size_limits"])
        if too_big:
            raise fail(f"{arguments.stack}: a carried value is above its margin of its size limit "
                       f"(contract ci.size_limits), which an apply would be refused or soon be: {'; '.join(too_big)}. Make it "
                       "smaller where it is carried: split a policy (a role takes up to 10 managed policies, as infra/aws-ci "
                       "roles.tf does), put a file in the image or the module rather than the definition or the binding")
        crowded = over_attached(plan)
        if crowded:
            raise fail(f"{arguments.stack}: a role would hold more managed policies than IAM allows: {'; '.join(crowded)}. "
                       "Move a statement into a policy the role already holds (same area first), or raise the account's "
                       "quota (Service Quotas, IAM 'Managed policies per role', at most 20)")
        wrong = invalid(plan, c["region"])
        if wrong:
            raise fail(f"{arguments.stack}: IAM's policy validation refuses what the apply would send: {'; '.join(wrong)}")
        elsewhere = held_elsewhere(c, arguments.stack, stack, plan)
        if elsewhere:
            raise fail(f"{arguments.stack}: the plan would create what another stack's state already holds: "
                       f"{'; '.join(elsewhere[:10])} ({len(elsewhere)} in all). A declaration that moved takes its state with "
                       "it (`tofu state mv` between the two states, before this lands); a new resource takes an address no other stack has")
        holds = still_held(plan)
        if holds:
            raise fail(f"{arguments.stack}: the apply would delete what running tasks still hold, which the API refuses: "
                       f"{'; '.join(holds)}. Take the hold off in one change and delete in the next, once its apply has run")
        down = taken_down(plan)
        if down:
            raise fail(f"{arguments.stack}: the apply would delete what production stands on: {'; '.join(down)}. A "
                       "declaration that moved takes a `moved` block (its revert, one the other way); a service that goes is "
                       "scaled to none first, a protected resource has its protection lifted first, each in a change of its own")
        back = put_back(plan)
        if back and arguments.command == "apply" and os.environ.get("GITHUB_EVENT_NAME") == "schedule":
            raise fail(f"{arguments.stack}: {', '.join(back)} went back to an older definition after the last apply, and the daily "
                       "run would bring the newer one back with nobody watching. Land what fixes it, or dispatch this workflow")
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
                          f"apply that has not converged", file=sys.stderr)
                else:
                    print(f"FAIL aws-stack: {arguments.stack} has changes that only an SSO apply makes", file=sys.stderr)
                return 3
            # A release run's empty plan is what an apply of these inputs leaves (Lakekeeper prod is planned here).
            if arguments.skip_unchanged and record and planned == 0:
                inputs_record(c, arguments.stack, stack, record)
            return 0
        if planned == 0:
            print(f"aws-stack: {arguments.stack} has nothing to apply", flush=True)
            if record:
                inputs_record(c, arguments.stack, stack, record)
            return 0
        # Kept only after an apply that ended: one that stops half way is planned again by the next run.
        inputs_record(c, arguments.stack, stack, "applying")
        if stack.get("snapshot_before_apply"):
            snapshot(c, stack, commit, database_work(stack, found))
        code = apply(stack_dir, env, plan_file, work, arguments.stack, inputs)
        if record and code == 0:
            inputs_record(c, arguments.stack, stack, record)
        if after_apply(arguments.stack):
            print(after_apply(arguments.stack), flush=True)
        return code
    finally:
        for path in (inputs, plan_file, backend, override, work / "release.tfvars.json"):
            path.unlink(missing_ok=True)
        shutil.rmtree(work / "state", ignore_errors=True)


def after_apply(name: str) -> str | None:
    """What the same SSO session applies next. Layer 0 (ci-root) comes with the layer-1 grants that read or use it, and
    CI's ci job applies those only when its aws-apply run is neither queued nor cancelled: until then every plan of
    ci-root is refused (2026-12-09, W133: the plan role could not read the new SSM document)."""
    if name == "ci-root":
        return ("aws-stack: next, in this same SSO session: python3 scripts/deploy/aws-stack.py apply ci "
                "(layer 1's grants for what layer 0 just made)")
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
    """The ID of an edge state lock that a finished release run left, from a failed plan's errors; None
    for any other failure or holder. The holder is a GitHub runner (`runner@…`); this run is
    the workflow's, so it holds the workflow's concurrency group; and no other run of the workflow is in progress. Then
    the holder's run has finished: a killed or timed-out job leaves its lock, and nothing else releases it. A lock
    held by anyone else (an SSO apply from a laptop) stays the error it is."""
    found = LOCK_INFO.search(errors)
    if found is None or found.group(2) != "runner" or not in_actions():
        return None
    if f"/{RELEASE_WORKFLOW}@" not in os.environ.get("GITHUB_WORKFLOW_REF", ""):
        return None
    running = gh(f"repos/{os.environ['GITHUB_REPOSITORY']}/actions/workflows/{pathlib.PurePosixPath(RELEASE_WORKFLOW).name}/runs?status=in_progress",
                 "--jq", ".workflow_runs[].id").split()
    if set(running) - {os.environ.get("GITHUB_RUN_ID", "")}:
        print(f"aws-stack: the state lock {found.group(1)} stays: another run of {RELEASE_WORKFLOW} is in progress", flush=True)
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


# --- the snapshot before an apply -------------------------------------------------------


def lakekeeper_environment(stack: dict) -> dict:
    return json.loads((PLATFORM / "config" / f"lakekeeper-{stack['environment']}.contract.json").read_text(encoding="utf-8"))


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
    """first the snapshots this step made of the environment's own instance are held to the newest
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
    # RDS refuses a snapshot of an instance that is not available, as during its daily backup.
    aws("rds", "wait", "db-instance-available", *region, "--db-instance-identifier", instance)
    aws("rds", "create-db-snapshot", *region, "--db-instance-identifier", instance, "--db-snapshot-identifier", made,
        "--tags", f"Key=perfectory-platform/pre-apply,Value={commit or 'laptop'}")
    aws("rds", "wait", "db-snapshot-available", *region, "--db-snapshot-identifier", made)
    print(f"aws-stack: snapshot {made} of {instance} is available, before {', '.join(work)}", flush=True)


# --- the presubmit plan and the alarm ---------------------------------------------------------------------


def planned_stacks(c: dict) -> dict[str, dict]:
    """The stacks CI plans: every AWS stack but those only a laptop's session reads."""
    return {name: stack for name, stack in stacks(c).items() if not stack.get("edge") and not stack.get("unplanned_by_ci")}


def read_where_the_branch_left(ref: str) -> dict[str, str]:
    """{stack: the digest of the files it reads} at the commit this branch left `ref` at, by that commit's own checkout,
    generated files and script. Empty, so every stack is planned, when that commit cannot say. A plan reads the states
    and every secret's description, which AWS bills, and takes six minutes of the runner."""
    tree = work_root() / "branch-base"
    git = ["git", "-C", str(ROOT)]

    def said(*command: str) -> str:
        return subprocess.run(command, capture_output=True, text=True, encoding="utf-8", check=True).stdout

    try:
        said(*git, "worktree", "add", "--force", "--detach", str(tree), said(*git, "merge-base", ref, "HEAD").strip())
        said(sys.executable, str(tree / "scripts/catalog/declared_definitions.py"), "generate", "--root", str(tree))
        return json.loads(said(sys.executable, str(tree / "scripts/deploy/aws-stack.py"), "reads"))
    except (subprocess.CalledProcessError, ValueError) as error:
        print(f"aws-stack: what the stacks read where the branch left main is unknown, so every stack is planned: "
              f"{redact(str(getattr(error, 'stderr', '') or error)).strip()[-300:]}", flush=True)
        return {}
    finally:
        subprocess.run([*git, "worktree", "remove", "--force", str(tree)], capture_output=True, check=False)


def plan_every_stack(sso_empty: bool = False, scoped: bool = False) -> tuple[str, bool]:
    """Every AWS stack (`ci.stacks` and the CI identity's fixed layer) planned without the lock with the images
    this checkout names: (the Markdown of their names, whether every plan succeeded). With `sso_empty` (a worker branch's
    presubmit), a stack only SSO applies must also plan empty, as main's aws-apply requires of it: a change to it lands
    only after its SSO apply (2026-12-20: descriptions edited in infra/aws-ci-root passed the branch's plan and stopped
    every aws-apply of main). check-plans leaves it out: its failure rolls infra/aws-ci back, which an SSO change is not.
    With `scoped` (the same presubmit), a stack whose files are those main last applied (its inputs record), or those of
    the commit the branch left main at, is not planned: the branch changes nothing it reads."""
    commit = subprocess.run(["git", "-C", str(ROOT), "rev-parse", "HEAD"], capture_output=True, text=True, check=True).stdout.strip()
    parts = ["Names only: the full plan is the laptop's.", ""]
    ok = True
    c = contract()
    left = read_where_the_branch_left("origin/main") if scoped else {}
    for name, stack in planned_stacks(c).items():
        if scoped:
            digest = inputs_digest(c, name, stack, None)
            same = digest is not None and digest["files"] == left.get(name)
            kept = inputs_record(c, name, stack) if digest and not same else None
            if same or (kept and kept.startswith("{") and json.loads(kept).get("files") == digest["files"]):
                print(f"aws-stack: {name}: this branch changes nothing it reads, not planned", flush=True)
                parts.append(f"#### `{name}`: this branch changes nothing it reads (contract ci.stack_inputs), not planned\n")
                continue
        summary = work_root() / f"{name}.summary.md"
        summary.parent.mkdir(parents=True, exist_ok=True)
        summary.unlink(missing_ok=True)
        sso_only = sso_empty and stack["applied_by"] not in APPLIED_IN_CI
        try:
            code = main(["plan", name, "--commit", commit, "--no-lock", *(["--from-copy"] if scoped else []), "--summary", str(summary),
                         *(["--require-no-changes"] if sso_only else [])])
        except SystemExit as stopped:
            print(stopped, file=sys.stderr, flush=True)
            ok = False
            parts.append(f"#### `{name}`: the plan failed (its errors are in the job's log)\n")
            continue
        parts.append(summary.read_text(encoding="utf-8"))
        if code:
            ok = False
            parts.append(f"#### `{name}`: only an SSO apply makes these changes; apply it with SSO before this lands\n")
    return "\n".join(parts), ok


def task_roots() -> list[str]:
    """The OpenTofu roots no stack names: applied inside a task (infra/identity-zitadel, by the identity config task).
    No plan ever reads them, so their validation and tests run on every event."""
    named = {stack["dir"] for stack in stacks(contract()).values()}
    found = sorted({str(path.parent.relative_to(PLATFORM)).replace("\\", "/") for path in (PLATFORM / "infra").glob("*/*.tf")})
    return [directory for directory in found if directory not in named]


def tested(directory: str) -> bool:
    """Whether the root has tests of its own."""
    return any((PLATFORM / directory / "tests").glob("*.tftest.hcl"))


def validate_every_stack(edge_only: bool = False) -> bool:
    """`tofu fmt -check` of every file; `tofu validate` of every stack directory (or only the edge stacks' and those with
    tests, which no plan runs) and every task root, with no backend and no credentials; then `tofu test` where a root
    has tests (tests/*.tftest.hcl, which ask no provider anything): validate cannot
    evaluate what depends on a provider's answer (aws-apply 48532733225, W130c: "string" + "string" in a local of
    infra/identity-zitadel passed validate and failed in the task)."""
    ok = tofu(PLATFORM / "infra", dict(os.environ), "fmt", "-check", "-diff", "-recursive", "-no-color", inputs=None) == 0
    if not ok:
        print("FAIL aws-stack: run `tofu fmt -recursive` in infra/ (the difference is above)", file=sys.stderr, flush=True)
    chosen = [stack["dir"] for stack in stacks(contract()).values() if stack.get("edge") or tested(stack["dir"]) or not edge_only]
    for directory in dict.fromkeys([*chosen, *task_roots()]):
        env = dict(os.environ, TF_DATA_DIR=str(work_root() / "validate" / directory.replace("/", "-")), TF_INPUT="0",
                   TF_PLUGIN_CACHE_DIR=str(work_root() / "plugins"))
        pathlib.Path(env["TF_PLUGIN_CACHE_DIR"]).mkdir(parents=True, exist_ok=True)
        with open(os.devnull, "w", encoding="utf-8") as quiet:
            initialized = tofu(PLATFORM / directory, env, "init", "-no-color", "-input=false", "-backend=false",
                               "-lockfile=readonly", inputs=None, stdout=quiet) == 0
        valid = initialized and tofu(PLATFORM / directory, env, "validate", "-no-color", inputs=None) == 0
        print(f"aws-stack: {directory} {'is valid' if valid else 'is NOT valid'}", flush=True)
        if valid and tested(directory):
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


# A worker branch: what the plan role trusts (contract ci.plan.branch_ref) and what change_scope.py calls a presubmit.
WORKER_BRANCH = "refs/heads/w/"
# The launch gate's merge-queue group (contract ci.plan.queue_ref), which the plan role trusts too.
QUEUE_GROUP = "refs/heads/gh-readonly-queue/main/"


def presubmit() -> int:
    """A worker branch's plan, before it goes to main (main takes direct pushes, so the branch's push is
    where a change is planned). Rebase onto main first: a plan made on
    an older main misses what main changed since (W136, 2026-12-15: #2368 and #2381 each fit the CI apply role's policy
    in their own plan and broke main's apply together)."""
    event, run_ref = os.environ.get("GITHUB_EVENT_NAME", ""), os.environ.get("GITHUB_REF", "")
    if not ((event == "push" and run_ref.startswith(WORKER_BRANCH)) or (event == "merge_group" and run_ref.startswith(QUEUE_GROUP))):
        print(f"aws-stack: {event or 'a run outside GitHub'} gets no plan role; validating every stack", flush=True)
        return 0 if validate_every_stack() else 1
    if not os.environ.get("AWS_ACCESS_KEY_ID"):
        raise fail("no plan role: the plan role trusts this repository's worker branches (refs/heads/w/*) and main's "
                   "merge-queue groups only")
    body, ok = plan_every_stack(sso_empty=True, scoped=True)
    # The edge stacks are not planned on a worker branch: their plan needs the edge tokens, which only main's
    # environment holds; they are validated, and the daily plan tells their drift.
    ok = validate_every_stack(edge_only=True) and ok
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


# --- what a release asks of a stack ----------------------------------------------------------------------


def superseded(runs: list[dict], run_id: int, started: str) -> dict | None:
    """The newest run of main's release that was there before this attempt of `run_id` started, when it is another."""
    newest = max((run for run in runs if run["created_at"] <= started), key=lambda run: run["id"], default=None)
    return newest if newest and newest["id"] > run_id else None


def current() -> int:
    if os.environ.get("GITHUB_RUN_ATTEMPT", "1") == "1":
        return 0
    repository, run_id = os.environ["GITHUB_REPOSITORY"], os.environ["GITHUB_RUN_ID"]
    started = json.loads(gh(f"repos/{repository}/actions/runs/{run_id}"))["run_started_at"]
    listed = json.loads(gh(f"repos/{repository}/actions/workflows/{pathlib.PurePosixPath(RELEASE_WORKFLOW).name}/runs?branch=main&per_page=100"))
    newer = superseded(listed["workflow_runs"], int(run_id), started)
    if newer:
        raise fail(f"this release is older than {newer['head_sha'][:12]}'s and would put its files and images back: run that one again "
                   f"({newer['html_url']}), or dispatch release.yml for main as it is")
    return 0


def asked(stack: dict, event: str) -> list[str]:
    """The command and the options `deploy` runs for `stack` in a run of this event."""
    if stack["applied_by"] not in APPLIED_IN_CI or (stack.get("edge") and event == "schedule"):
        return ["plan", "--no-lock", "--require-no-changes"]
    return ["apply", "--skip-unchanged"] if event == "push" else ["apply"]


def moving(c: dict, commit: str, apply: Callable[[], int]) -> int:
    """`apply`, written down where the word `back` finds it (contract says): that release `commit` moves production, since
    when, the digest of what makes its database, and how it ended. One that cannot be written down moves nothing: a release
    missing between two others would let `back` go past the database it changed. An end that cannot be is told: that
    release is then none to go back to."""
    began = datetime.datetime.now(datetime.timezone.utc)
    name = f"{c['says']['moves_prefix']}{began:%Y-%m-%dT%H%M%SZ}-{commit}"
    database = hashlib.sha256(release_before.run("git", "ls-files", "--stage", "--", *release_before.DATABASE, root=ROOT).encode()).hexdigest()

    def write(key: str, body: dict) -> None:
        path = work_root() / "moved.json"
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(json.dumps(body), encoding="utf-8")
        aws("s3api", "put-object", "--bucket", c["says"]["bucket"], "--key", key, "--body", str(path),
            "--content-type", "application/json", "--if-none-match", "*", "--checksum-algorithm", "CRC32")

    write(f"{name}.json", {"commit": commit, "began": f"{began:%Y-%m-%dT%H:%M:%SZ}", "database": database})
    ended = "failure"
    try:
        code = apply()
        ended = "failure" if code else "success"
        return code
    finally:
        try:
            write(f"{name}.done.json", {"ended": ended})
        except SystemExit as refused:
            print(f"::warning::{name}.done.json was not written down: {refused}", flush=True)


def deploy(arguments: argparse.Namespace) -> int:
    stack = stacks(contract()).get(arguments.stack)
    if stack is None:
        raise fail(f"no stack {arguments.stack} in ci.stacks, ci.root or ci.cloudflare.stacks")
    command, *options = asked(stack, os.environ.get("GITHUB_EVENT_NAME", ""))
    options += ["--summary", arguments.summary] if arguments.summary else []
    options += ["--github-output"] if arguments.github_output else []
    ran = functools.partial(main, [command, arguments.stack, "--commit", arguments.commit, *options])
    # The stack of the services that answer people.
    return moving(contract(), arguments.commit, ran) if (command, arguments.stack) == ("apply", "platform") else ran()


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
    or, when the state recorded none, as it was before its last change up to `commit`: the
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
        each.add_argument("--commit", help="the release the stack records (40 hex); its checkout names the images")
        each.add_argument("--summary", help="append the plan's names to this Markdown file")
        each.add_argument("--no-lock", action="store_true", help="plan without taking the state's lock (read-only)")
        each.add_argument("--from-copy", action="store_true",
                          help="plan an AWS stack from one download of its state, without asking AWS for each resource again")
        each.add_argument("--require-no-changes", action="store_true", help="exit 3 when the plan is not empty")
        each.add_argument("--github-output", action="store_true", help="write changes=true|false and changed=<addresses> to GITHUB_OUTPUT")
        each.add_argument("--tree", help=argparse.SUPPRESS)
        each.add_argument("--rollback", action="store_true", help=argparse.SUPPRESS)
        each.add_argument("--skip-unchanged", action="store_true",
                          help="plan nothing when the stack's inputs are those its record kept at its last apply (a release's run)")
    release = sub.add_parser("deploy", help="what the run's event asks of a stack")
    release.add_argument("stack")
    release.add_argument("--commit", required=True, help="the release's commit")
    release.add_argument("--summary", help="append the plan's names to this Markdown file")
    release.add_argument("--github-output", action="store_true", help="as of plan and apply")
    sub.add_parser("current", help="refuse a release started again once main had a newer one")
    sub.add_parser("presubmit")
    sub.add_parser("reads", help="the digest of the files each planned stack reads in this checkout, as JSON (presubmit's comparison)")
    check = sub.add_parser("check-plans", help="plan every AWS stack without the lock (the self-check after an apply of infra/aws-ci)")
    check.add_argument("--summary", help="append the plans' names to this Markdown file")
    back = sub.add_parser("rollback", help="apply a stack as it was before its last change")
    back.add_argument("stack")
    back.add_argument("--commit", required=True, help="the commit whose infra/aws-ci was applied")
    back.add_argument("--to", help="the source_commit the stack's state recorded before that apply (the ci job's output previous)")
    alarm = sub.add_parser("notify")
    alarm.add_argument("stack")
    alarm.add_argument("--commit", required=True)
    alarm.add_argument("--run", required=True, help="the run's address")
    arguments = parser.parse_args(argv)
    if arguments.command == "deploy":
        return deploy(arguments)
    if arguments.command == "current":
        return current()
    if arguments.command == "presubmit":
        return presubmit()
    if arguments.command == "reads":
        c = contract()
        read = {name: inputs_digest(c, name, stack, None) for name, stack in planned_stacks(c).items()}
        print(json.dumps({name: digest["files"] for name, digest in read.items() if digest}))
        return 0
    if arguments.command == "check-plans":
        body, ok = plan_every_stack()
        if arguments.summary:
            with open(arguments.summary, "a", encoding="utf-8") as handle:
                handle.write(f"### The plan role plans every stack\n\n{body}\n")
        print(f"aws-stack: {'every stack plans' if ok else 'a stack does NOT plan'} as this role", flush=True)
        return 0 if ok else 1
    if arguments.command == "rollback":
        return rollback(arguments.stack, arguments.commit, arguments.to or None)
    if arguments.command == "notify":
        return notify(arguments.stack, arguments.commit, arguments.run)
    if arguments.command == "apply" and (arguments.no_lock or arguments.from_copy):
        raise fail("an apply takes the lock, and the state itself")
    return run(arguments)


if __name__ == "__main__":
    sys.exit(main())
