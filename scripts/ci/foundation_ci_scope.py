#!/usr/bin/env python3
"""Select Foundation CI's expensive integration gates from changed repository paths.

The workflow always starts. Its `scope` job asks `--skipped-jobs` which jobs have no work, and
those never take a runner.
A job that runs still asks `--gate` for itself and guards every step, as before.
"""

from __future__ import annotations

import argparse
import json
import os
import subprocess
import sys
from pathlib import Path, PurePosixPath
from typing import Iterable, Mapping

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "catalog"))
sys.path.insert(0, str(Path(__file__).resolve().parent))
import change_scope  # noqa: E402
import declared_definitions  # noqa: E402


GATES = (
    "compose-smoke",
    "static-release-toolchain-windows",
    "dagster-aws",
)

# The jobs a presubmit run (a worker-branch push, read as a pull request) leaves to the push to main, which still
# selects them by path, as do a manual run and the nightly one: tools/ci/change-scope.json `postsubmit` (a
# worker branch runs the fast checks only). A presubmit keeps what catches its
# own mistakes cheaply: the Rust job (fmt, clippy, the unit tests of the crates it reaches), the Python and Node
# suites, the supply-chain gates and the guards (258 pull-request runs, 2026-11-12..19, only 3 of
# their failures were first caught by a job now listed there).
WORKFLOW = "foundation-ci.yml"
CONTRACT = change_scope.load_contract()
POSTSUBMIT = change_scope.postsubmit_jobs(CONTRACT, WORKFLOW)
# The one POSTSUBMIT job a presubmit keeps when the change can alter what a database test finds
# (`reaches_database_tests`): a permission or schema fault otherwise reached main under a green branch.
POSTGRES_JOB = "postgres-integration"
# Where a crate says it holds such a test; `cargo xtask integration` finds its targets by the same words.
DATABASE_TEST = '#[ignore = "live:postgres'

# Which changed path calls for which job: tools/ci/change-scope.json `jobs` (SSOT 34), the one list beside the
# workflow's own inputs, which `change_scope.py check` holds them inside. Globs name owned components rather than
# files, so an added source file inherits its gate. A lock, the toolchain or the selection mechanism itself has an
# unbounded blast radius: `every-gate` selects them all.
JOB_PATHS = change_scope.job_paths(CONTRACT, WORKFLOW)
EVERY_GATE = "every-gate"
RULES = {gate: JOB_PATHS[gate] for gate in GATES}

# The jobs `--skipped-jobs` may name besides the gates. Each has no work when:
# rust-quality and postgres-integration: the change reaches no crate (`change_scope.py crates`);
# suites: it selects no Python or Node suite (`change_scope.py suites`); supply-chain: it changes
# no manifest, lock, cargo-deny policy or pinned tool (SUPPLY_CHAIN_RULE).
CRATE_JOBS = ("rust-quality", POSTGRES_JOB)
SUITE_JOB = "suites"
SUPPLY_CHAIN_JOB = "supply-chain"
# The release build as a dry run (no attestation, no push). It has work exactly when
# merging would give main a release build: the release workflow's own scope
# (tools/ci/change-scope.json), asked of the same change. It runs only when someone starts Foundation
# CI by hand on a branch (workflow_dispatch); a push to main and the nightly run leave it to the
# release workflow, which builds main for real.
# 2026-10-29: #939 compiled in a file the publisher image lacked; every pull request passed and
# every release build on main failed for 11 hours.
# The merge queue no longer runs it. It was the longest
# job of every queue run (25 green runs on 2026-11-24: median 1,053 s, the six slowest 2,340-3,312 s,
# up to 49 minutes of a 50-minute run) while each entry waited on it, and the queue builds few
# entries at once. A change that breaks the release now fails main's release build, which stops the
# deploy and raises FoundationReleaseMissing instead of dropping the entry.
RELEASE_JOB = "release-image"
RELEASE_WORKFLOW = "foundation-release-build.yml"
RELEASE_EVENTS = frozenset({"workflow_dispatch"})
# The AWS images as a check run (scripts/deploy/aws-images-build.py --check-only): the arm64 builds from main's cache
# read-only and the same image checks, nothing pushed. On a push to main whose change reaches what those images are
# built from (AWS_IMAGES_RULE), and by hand; a presubmit leaves it to main (POSTSUBMIT). 2026-12-02: release
# 092c53bf's maintenance check failed on main, where these checks ran alone, and no release reached AWS until the
# fix. A change to the publisher's crates outside its service directory is still checked by main's release build only.
AWS_IMAGES_JOB = "aws-images"
AWS_IMAGES_EVENTS = frozenset({"pull_request", "push", "workflow_dispatch"})
AWS_IMAGES_RULE = JOB_PATHS[AWS_IMAGES_JOB]
WORKSPACE = "platforms/foundation-platform"
# What cargo-deny and the SBOM read (every Cargo.toml of the workspace, the deny policy, the pinned tools) and any
# lock (every-gate). Advisories change without a commit: the nightly full run and dependency-advisories.yml.
SUPPLY_CHAIN_RULE = JOB_PATHS[SUPPLY_CHAIN_JOB]

# Independent witnesses are regression guards, not a second matcher. Every
# category must retain at least one concrete path whose removal from RULES makes
# validation fail before any CI decision is emitted.
REQUIRED_WITNESSES = {
    "compose-smoke": {
        "compose definition": "platforms/foundation-platform/docker-compose.yml",
        "build context": "platforms/foundation-platform/.dockerignore",
        "bootstrap contract": "platforms/foundation-platform/infra/compose/bootstrap-foundation.sql",
        "migration": "platforms/foundation-platform/migrations/20260719000001_foundation_platform_schema.sql",
        "service image": "platforms/foundation-platform/services/foundation-api/Dockerfile",
    },
    "static-release-toolchain-windows": {
        "tool contract": "platforms/foundation-platform/config/static-release-toolchain.contract.json",
        "installer": "scripts/tiles/static_release_toolchain_contract.py",
        "embedded verifier": "platforms/foundation-platform/crates/publisher/foundation-publisher-tiles/src/static_release_toolchain.rs",
        "command entrypoint": "platforms/foundation-platform/services/foundation-outbox-publisher/src/main.rs",
        "Windows gate entrypoint": "platforms/foundation-platform/crates/publisher/foundation-publisher-tiles/src/bin/verify-static-release-toolchain.rs",
    },
    "dagster-aws": {
        "runner": "scripts/verify/foundation-dagster-aws.sh",
        "lock": "platforms/foundation-platform/orchestration/deploy/requirements-aws.txt",
        "ci lock": "platforms/foundation-platform/orchestration/deploy/requirements-ci.txt",
        "dg project": "platforms/foundation-platform/orchestration/dg.toml",
        "image": "platforms/foundation-platform/orchestration/deploy/Dockerfile.aws",
    },
}


def normalize_path(raw_path: str) -> str:
    normalized = raw_path.replace("\\", "/").removeprefix("./")
    path = PurePosixPath(normalized)
    if not normalized or path.is_absolute() or ".." in path.parts:
        raise ValueError(f"changed path must be repository-relative: {raw_path!r}")
    return path.as_posix()


def _matches_rule(path: str, globs: Iterable[str]) -> bool:
    return any(change_scope.glob_regex(glob).match(path) for glob in globs)


def _runs_all(path: str) -> bool:
    return _matches_rule(path, JOB_PATHS[EVERY_GATE])


def validate_rules(rules: Mapping[str, list[str]] = RULES) -> None:
    if set(rules) != set(GATES):
        raise ValueError(f"gate set drift: expected {sorted(GATES)}, got {sorted(rules)}")
    for gate, rule in rules.items():
        if not rule or len(rule) != len(set(rule)):
            raise ValueError(f"{gate} must list a non-empty, duplicate-free set of globs")
        for label, witness in REQUIRED_WITNESSES[gate].items():
            if not _matches_rule(witness, rule):
                raise ValueError(
                    f"required witness is not covered: gate={gate} category={label} path={witness}"
                )


def classify_paths(
    paths: Iterable[str], rules: Mapping[str, list[str]] = RULES
) -> set[str]:
    validate_rules(rules)
    normalized_paths = {normalize_path(path) for path in paths}
    if any(_runs_all(path) for path in normalized_paths):
        return set(GATES)
    return {
        gate
        for gate, rule in rules.items()
        if any(_matches_rule(path, rule) for path in normalized_paths)
    }


def git_changed_paths(repository: Path, base: str, head: str) -> set[str]:
    command = [
        "git",
        "-C",
        str(repository),
        "diff",
        "--name-only",
        "-z",
        "--no-renames",
        # Three dots: what the head added since it left the base. Two dots compared the trees, so
        # every file main changed after the branch point counted as this change (#700 ran all
        # gates, Spark included, for a publisher crate, because main had moved a workflow).
        f"{base}...{head}",
    ]
    completed = subprocess.run(command, check=True, capture_output=True)
    # A definition change is a change of every artifact it generates.
    return declared_definitions.with_generated(
        os.fsdecode(raw_path) for raw_path in completed.stdout.split(b"\0") if raw_path
    )


def comparable(event_name: str, base: str, head: str) -> bool:
    """Whether the event has a base and head whose changed paths can narrow the gates."""
    return event_name != "workflow_dispatch" and bool(base) and bool(head) and set(base) != {"0"}


def path_selected_gates(
    *,
    event_name: str,
    base: str,
    head: str,
    repository: Path | None = None,
    paths: Iterable[str] | None = None,
) -> set[str]:
    """The gates the changed paths call for, before a presubmit leaves any to the push to main."""
    validate_rules()
    if not comparable(event_name, base, head):
        return set(GATES)
    changed = set(paths) if paths is not None else git_changed_paths(repository or Path.cwd(), base, head)
    return classify_paths(changed)


def deferred_gates(event_name: str, path_selected: set[str]) -> set[str]:
    """The path-selected gates a presubmit run leaves to the push to main (POSTSUBMIT)."""
    return set(path_selected) & POSTSUBMIT if event_name == "pull_request" else set()


def selected_gates(
    *,
    event_name: str,
    base: str,
    head: str,
    repository: Path | None = None,
    paths: Iterable[str] | None = None,
) -> set[str]:
    if paths is None and comparable(event_name, base, head):
        paths = git_changed_paths(repository or Path.cwd(), base, head)
    by_path = path_selected_gates(event_name=event_name, base=base, head=head, paths=paths)
    return by_path - deferred_gates(event_name, by_path)


def deferral_warning(gate: str) -> str:
    """A workflow annotation, so the run's page says the job did not run here."""
    return (
        f"::warning title={gate} deferred to main push::This change reaches {gate}, which a worker branch "
        "leaves to the push to main (tools/ci/change-scope.json postsubmit). It has not run here; "
        "it runs on main after the push."
    )


def supply_chain_selected(paths: Iterable[str] | None, crates_all: bool) -> bool:
    if paths is None or crates_all:
        return True
    for raw in paths:
        path = normalize_path(raw)
        if _runs_all(path) or _matches_rule(path, SUPPLY_CHAIN_RULE):
            return True
    return False


def aws_images_selected(event_name: str, paths: Iterable[str] | None) -> bool:
    """Whether the change reaches the AWS images (AWS_IMAGES_JOB) on an event that checks them; unknown paths: yes."""
    if event_name not in AWS_IMAGES_EVENTS:
        return False
    if paths is None:
        return True
    return any(_runs_all(normalize_path(raw)) or _matches_rule(normalize_path(raw), AWS_IMAGES_RULE) for raw in paths)


def release_image_selected(event_name: str, paths: Iterable[str] | None) -> bool:
    """Whether the change would get a release build on main (RELEASE_JOB); unknown paths: yes."""
    if event_name not in RELEASE_EVENTS:
        return False
    run, _ = change_scope.decide(
        change_scope.load_contract(), RELEASE_WORKFLOW, event_name, None if paths is None else set(paths)
    )
    return run


def reaches_database_tests(paths: Iterable[str] | None, root: Path = change_scope.ROOT) -> bool:
    """Whether the change edits Rust or SQL that a crate with a database test is built from; unknown paths: yes.
    A lock, a definition or a config file alone selects crates too, but leaves this job to the push to main."""
    if paths is None:
        return True
    edited = {path for path in paths if path.endswith((".rs", ".sql", "/Cargo.toml"))}
    if not edited:
        return False
    members = change_scope.workspace_members(root, WORKSPACE)
    tracked = sorted(set(change_scope.checkout_files(root)) | edited)
    reads = change_scope.member_reads(root, WORKSPACE, members, tracked)
    selected, changed, _, _ = change_scope.decide_crates(CONTRACT, WORKSPACE, "pull_request", edited, members, reads)
    if selected is None:
        return True
    return any(
        DATABASE_TEST in source.read_text(encoding="utf-8")
        for name in change_scope.closure(members, changed)
        for source in (root / members[name][0]).rglob("*.rs")
    )


def left_by_presubmit(database_tests: bool) -> frozenset[str]:
    """The jobs a presubmit leaves to the push to main."""
    return POSTSUBMIT - {POSTGRES_JOB} if database_tests else POSTSUBMIT


def skipped_jobs(
    *, selected: set[str], paths: Iterable[str] | None, crates_answer: str, suites_answer: str,
    event_name: str, database_tests: bool = False,
) -> list[str]:
    """The Foundation CI jobs with no work, from the gate selection and the crate
    and suite selectors' answers. An empty (unreadable) answer skips none of its jobs.
    `database_tests`: `reaches_database_tests`, which only a presubmit asks."""
    skipped = {gate for gate in GATES if gate not in selected}
    if not release_image_selected(event_name, paths):
        skipped.add(RELEASE_JOB)
    if not aws_images_selected(event_name, paths):
        skipped.add(AWS_IMAGES_JOB)
    crate_lines = crates_answer.splitlines()
    crates_kind = crate_lines[0].split("\t", 1)[0] if crate_lines else ""
    if crates_kind == "some" and not any(line.startswith("affected\t") for line in crate_lines):
        skipped.update(CRATE_JOBS)
    suite_lines = suites_answer.splitlines()
    if len(suite_lines) == 1 and suite_lines[0].split("\t", 1)[0] == "some":
        skipped.add(SUITE_JOB)
    if not supply_chain_selected(paths, crates_kind != "some"):
        skipped.add(SUPPLY_CHAIN_JOB)
    if event_name == "pull_request":
        skipped.update(left_by_presubmit(database_tests))
    return sorted(skipped)


def left_to_main_push(
    *, paths: Iterable[str] | None, crates_answer: str, suites_answer: str, database_tests: bool = False
) -> list[str]:
    """The POSTSUBMIT jobs besides the gates this presubmit would have run: what the push to main runs."""
    on_main = skipped_jobs(
        selected=set(GATES), paths=paths, crates_answer=crates_answer, suites_answer=suites_answer, event_name="push",
    )
    return sorted(job for job in left_by_presubmit(database_tests) - set(GATES) if job not in on_main)


def _selector(command: str) -> str:
    """One `change_scope.py` answer for the workspace; empty when unreadable."""
    try:
        return subprocess.run(
            [sys.executable, str(Path(__file__).with_name("change_scope.py")), command, "--workspace", WORKSPACE],
            check=True,
            capture_output=True,
            text=True,
        ).stdout
    except (OSError, subprocess.CalledProcessError) as error:
        print(f"foundation-ci-scope: {command} selection unreadable, its jobs run: {error}", file=sys.stderr)
        return ""


def skipped_jobs_main(args: argparse.Namespace) -> int:
    skipped: list[str] = []
    if args.affected == "true":
        try:
            paths = (
                git_changed_paths(args.repository, args.base, args.head)
                if comparable(args.event_name, args.base, args.head) else None
            )
            selected = selected_gates(event_name=args.event_name, base=args.base, head=args.head, paths=paths)
            by_path = path_selected_gates(event_name=args.event_name, base=args.base, head=args.head, paths=paths)
        except (OSError, subprocess.CalledProcessError) as error:
            # Nothing is known about the change: every gate is taken as selected. A presubmit
            # still leaves them to the push to main, as it leaves the other POSTSUBMIT jobs.
            print(f"foundation-ci-scope: git comparison unavailable, every gate is selected: {error}", file=sys.stderr)
            paths, by_path = None, set(GATES)
            selected = by_path - deferred_gates(args.event_name, by_path)
        crates_answer, suites_answer = _selector("crates"), _selector("suites")
        database_tests = args.event_name == "pull_request" and reaches_database_tests(paths)
        skipped = skipped_jobs(
            selected=selected, paths=paths, crates_answer=crates_answer, suites_answer=suites_answer,
            event_name=args.event_name, database_tests=database_tests,
        )
        if args.event_name == "pull_request":
            # The gate jobs do not start on a presubmit, so their own warning (`--gate`) is never
            # printed there: the scope job says what the push to main will run.
            left = sorted(deferred_gates(args.event_name, by_path))
            left += left_to_main_push(
                paths=paths, crates_answer=crates_answer, suites_answer=suites_answer, database_tests=database_tests,
            )
            for job in left:
                print(deferral_warning(job))
    print(json.dumps({"affected": args.affected, "skipped_jobs": skipped}, sort_keys=True))
    with args.github_output.open("a", encoding="utf-8", newline="\n") as output:
        output.write(f"skipped={json.dumps(skipped)}\n")
    return 0


def parse_args(argv: list[str] | None = None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--gate", choices=GATES)
    mode.add_argument("--skipped-jobs", action="store_true", help="write skipped=<JSON list> to --github-output")
    parser.add_argument("--affected", choices=("true", "false"), help="the scope job's answer, for --skipped-jobs")
    parser.add_argument("--event-name", required=True)
    parser.add_argument("--base", default="")
    parser.add_argument("--head", default="")
    parser.add_argument("--repository", type=Path, default=Path.cwd())
    parser.add_argument("--github-env", type=Path)
    parser.add_argument("--github-output", type=Path)
    args = parser.parse_args(argv)
    if args.gate and not args.github_env:
        parser.error("--gate needs --github-env")
    if args.skipped_jobs and (not args.github_output or not args.affected):
        parser.error("--skipped-jobs needs --affected and --github-output")
    ref = os.environ.get("GITHUB_REF", "")
    event, args.base = change_scope.presubmit(args.event_name, args.base, args.head, ref, args.repository)
    # A push to main is the postsubmit: narrowed by path from the commit it moved main from, like a
    # presubmit, but it stays a push, so it runs the POSTSUBMIT jobs its paths select instead of leaving them. The
    # launch gate's merge-queue run is that push before it happens (main only ever gets what the queue ran): read as one.
    if args.event_name == "merge_group":
        args.event_name = "push"
    elif not (args.event_name == "push" and ref == change_scope.MAIN_REF):
        args.event_name = event
    return args


def main(argv: list[str] | None = None) -> int:
    args = parse_args(argv)
    if args.skipped_jobs:
        return skipped_jobs_main(args)
    fallback_reason = None
    deferred: set[str] = set()
    try:
        paths = (
            git_changed_paths(args.repository, args.base, args.head)
            if comparable(args.event_name, args.base, args.head) else None
        )
        by_path = path_selected_gates(event_name=args.event_name, base=args.base, head=args.head, paths=paths)
        deferred = deferred_gates(args.event_name, by_path)
        selected = by_path - deferred
    except (OSError, subprocess.CalledProcessError) as error:
        # A cost optimization must never turn an uncomparable change into a
        # silent pass. Run all gates when the comparison cannot be established.
        selected = set(GATES)
        fallback_reason = f"git comparison unavailable: {error}"

    gate_selected = args.gate in selected
    if args.gate in deferred:
        print(deferral_warning(args.gate))
    with args.github_env.open("a", encoding="utf-8", newline="\n") as github_env:
        github_env.write(f"FOUNDATION_CI_GATE_SELECTED={str(gate_selected).lower()}\n")

    print(
        json.dumps(
            {
                "gate": args.gate,
                "selected": gate_selected,
                "selected_gates": sorted(selected),
                "deferred_to_main_push": sorted(deferred),
                "fallback_reason": fallback_reason,
            },
            ensure_ascii=False,
            sort_keys=True,
        )
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
