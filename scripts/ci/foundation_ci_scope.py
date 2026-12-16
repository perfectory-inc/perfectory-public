#!/usr/bin/env python3
"""Select Foundation CI's expensive integration gates from changed repository paths.

The workflow always starts. Its `scope` job asks `--skipped-jobs` which jobs have no work, and
those never take a runner (root ADR-0324); required/foundation admits exactly those as skipped.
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
import declared_definitions  # noqa: E402


GATES = (
    "boundary-slice",
    "compose-smoke",
    "spark-runtime",
    "static-release-toolchain-windows",
    "dagster-observe",
)

# Gates a pull request leaves to the merge queue (root ADR-0199). The boundary slice compiles the
# publisher cold inside a container and took 15 of a pull request's 21 minutes on 2026-10-12; the
# merge group, a push to main and a manual run still select it by path exactly as before, so
# nothing reaches main without it. A pull request only waits less for its first verdict.
# Root ADR-0580 (amended 2026-11-20): every gate is left to the merge queue, and so is the Postgres
# integration job (PULL_REQUEST_LEAVES below). A pull request keeps what catches its own mistakes
# cheaply: the Rust job (fmt, clippy, the unit tests of the crates it reaches), the Python and Node
# suites, the supply-chain gates and the repository guards. Measured on 258 pull-request runs,
# 2026-11-12..19: a run took 64.6 runner-minutes and 8.4 runner starts on average against a cap of
# 20 concurrent jobs, and only 3 failures in those 8 days were a pull request's own mistake that
# one of the jobs moved here was the first to catch (Spark 2, Postgres 1; the release dry run,
# moved earlier, 1; the suites caught 8 and stay). Those now fail in the merge group instead and
# drop the entry.
# Root ADR-0580 revision 2026-12-03 (W126e): a pull request runs the Spark runtime tests when it changes a path of
# their own rule, and only the files that change reaches (foundation_spark_shards.py). A run-all path alone (a lock,
# this workflow) still leaves them to the merge group. 2026-12-03: S #1854 first failed a Spark test in the merge
# group and lost an hour and a queue cycle.
PULL_REQUEST_GATES = frozenset({"spark-runtime"})
# The lakehouse contract artifact the Spark jobs read every table's shape from (platform_contracts.DEFAULT_CONTRACTS_PATH,
# held equal by test_foundation_spark_shards.py). A change to it selects the Spark gate, and foundation_spark_shards.py
# runs the files that name a table whose contract the change altered. 2026-12-10: #2245 gave gold.parcel_public_auction
# the row-versions shape here; the gate was skipped, and main's Spark tests failed from its merge on.
SPARK_CONTRACTS = "platforms/foundation-platform/infra/lakehouse/contracts/industrial_complex_lakehouse_contracts.json"
MERGE_QUEUE_ONLY = frozenset(GATES) - PULL_REQUEST_GATES
# Jobs that are not path-selected gates and a pull request leaves to the merge queue all the same.
PULL_REQUEST_LEAVES = ("postgres-integration",)

# Changes to dependency locks or the path-selection mechanism itself have an
# unbounded blast radius. Running every gate is the safe default.
RUN_ALL_RULE = {
    "exact": [
        ".cargo/config.toml",
        ".github/workflows/foundation-ci.yml",
        "platforms/foundation-platform/Cargo.toml",
        "rust-toolchain.toml",
        "scripts/ci/foundation_ci_scope.py",
    ],
    "basenames": ["Cargo.lock", "pnpm-lock.yaml"],
}

# This is the classification SSOT. Prefixes deliberately describe owned
# components rather than individual files: an added source file then inherits the
# correct gate without requiring a filter edit.
RULES = {
    "boundary-slice": {
        "exact": [
            "platforms/foundation-platform/config/static-release-toolchain.contract.json",
            "tools/container-images.env",
            "tools/verify-image/Dockerfile",
        ],
        "prefixes": [
            "platforms/foundation-platform/crates/catalog/",
            "platforms/foundation-platform/crates/foundation-contracts/",
            "platforms/foundation-platform/crates/foundation-outbox/",
            "platforms/foundation-platform/crates/foundation-shared-kernel/",
            "platforms/foundation-platform/crates/lakehouse/",
            "platforms/foundation-platform/crates/normalization/",
            # The publisher's lane library crates (root ADR-0200) build into the same executable.
            "platforms/foundation-platform/crates/publisher/",
            "platforms/foundation-platform/migrations/",
            "platforms/foundation-platform/services/foundation-api/",
            "platforms/foundation-platform/services/foundation-outbox-publisher/",
            "scripts/tiles/",
        ],
    },
    "compose-smoke": {
        "exact": [
            "platforms/foundation-platform/compose.lakehouse.yml",
            "platforms/foundation-platform/compose.observability.yml",
            "platforms/foundation-platform/.dockerignore",
            "platforms/foundation-platform/docker-compose.yml",
            "platforms/foundation-platform/scripts/compose-smoke.sh",
        ],
        "prefixes": [
            "platforms/foundation-platform/crates/catalog/",
            "platforms/foundation-platform/crates/foundation-contracts/",
            "platforms/foundation-platform/crates/foundation-shared-kernel/",
            "platforms/foundation-platform/crates/lakehouse/",
            "platforms/foundation-platform/crates/normalization/",
            "platforms/foundation-platform/infra/compose/",
            "platforms/foundation-platform/infra/db/init/",
            "platforms/foundation-platform/migrations/",
            "platforms/foundation-platform/services/foundation-api/",
        ],
    },
    "spark-runtime": {
        "exact": [
            "platforms/foundation-platform/compose.lakehouse.yml",
            # The contract every Spark job reads its tables' shapes from; foundation_spark_shards.py runs only the
            # files naming a table whose contract changed (SPARK_CONTRACTS below).
            "platforms/foundation-platform/infra/lakehouse/contracts/industrial_complex_lakehouse_contracts.json",
            "platforms/foundation-platform/infra/lakehouse/contracts/lakehouse-engine.contract.json",
            # Which files each shard runs (root ADR-0365): a change here runs them all.
            "scripts/ci/foundation-spark-runtime-durations.json",
            "scripts/ci/foundation_spark_shards.py",
            # How the packages are resolved before any file starts.
            "scripts/ci/spark-packages.sh",
            "scripts/ci/test_foundation_spark_runtime_files.py",
            "scripts/ci/test_foundation_spark_shards.py",
            "scripts/ci/test_spark_packages.py",
            "scripts/verify/foundation-spark-runtime-files.sh",
            "scripts/verify/foundation-spark-runtime.sh",
        ],
        "prefixes": [
            # A by-PNU document record holds the keys Spark writes into the documents' JSON.
            "platforms/foundation-platform/contracts/by-pnu-documents/",
            "platforms/foundation-platform/infra/lakehouse/spark/",
        ],
    },
    "static-release-toolchain-windows": {
        "exact": [
            "platforms/foundation-platform/config/static-release-toolchain.contract.json",
            # The embedded verifier is built from the tile lane crate (root ADR-0200).
            "platforms/foundation-platform/crates/publisher/foundation-publisher-tiles/Cargo.toml",
            "platforms/foundation-platform/services/foundation-outbox-publisher/Cargo.toml",
            "platforms/foundation-platform/services/foundation-outbox-publisher/src/main.rs",
            "platforms/foundation-platform/crates/publisher/foundation-publisher-tiles/src/static_release_toolchain.rs",
            # The Windows gate runs the verifier through this crate's own binary (root ADR-0581).
            "platforms/foundation-platform/crates/publisher/foundation-publisher-tiles/src/bin/verify-static-release-toolchain.rs",
            "scripts/tiles/static_release_toolchain_contract.py",
        ],
        "prefixes": [
            "platforms/foundation-platform/tests/static_release_toolchain/",
        ],
    },
    # The Dagster observer (root ADR-0333 stage 0): its image and code location, and the contracts its
    # assets are generated from, each of which the parity test replays a recorded day through.
    "dagster-observe": {
        "exact": [
            "platforms/foundation-platform/compose.orchestration.yml",
            "platforms/foundation-platform/config/r2-connections.contract.json",
            "platforms/foundation-platform/docs/catalog/pipeline-graph.v1.json",
            "platforms/foundation-platform/infra/datahub/dataset_names.py",
            # The publish checks read the current-row rule and the photo producer (root ADR-0432).
            "platforms/foundation-platform/infra/lakehouse/contracts/industrial_complex_lakehouse_contracts.json",
            "platforms/foundation-platform/infra/lakehouse/spark/jobs/platform_contracts.py",
            "platforms/foundation-platform/orchestration/dags/job_specs.py",
            # A proxied job's `run` task, run in the release's Airflow image (root ADR-0431 §5).
            "platforms/foundation-platform/orchestration/dags/foundation_jobs.py",
            "platforms/foundation-platform/orchestration/tests/test_airflow_proxied_run.py",
            "platforms/foundation-platform/orchestration/tests/test_job_dags.py",
            "platforms/foundation-platform/orchestration/jobs.v1.json",
            "platforms/foundation-platform/orchestration/tests/test_dagster_observe.py",
            "platforms/foundation-platform/orchestration/tests/test_dagster_dual_run.py",
            "platforms/foundation-platform/orchestration/tests/test_dagster_decide.py",
            "platforms/foundation-platform/orchestration/tests/test_dagster_publish_checks.py",
            "platforms/foundation-platform/orchestration/tests/test_dagster_contract_checks.py",
            # The AWS location's load lanes run the quality job's evaluation of the contracts (W109f).
            "platforms/foundation-platform/scripts/ops/data-quality-check.py",
            "platforms/foundation-platform/scripts/ops/internal_http.py",
            "platforms/foundation-platform/orchestration/tests/test_dagster_systemd_pipes.py",
            # What may change Dagster, and who may ask (root ADR-0565 §8): the gate's rules, the host's
            # writer, and their tests, which replay both callers' requests against Dagster itself.
            "platforms/foundation-platform/orchestration/dags/dagster_writes.py",
            "platforms/foundation-platform/scripts/deploy/job_orchestrator.py",
            "platforms/foundation-platform/orchestration/tests/test_dagster_writer_gate.py",
            "platforms/foundation-platform/orchestration/tests/test_dagster_job_orchestrator.py",
            # The job list as it was before the AWS move, which the host's Dagster tests read (root ADR-0625).
            "platforms/foundation-platform/orchestration/tests/moved_off.py",
            "scripts/verify/foundation-dagster-observe.sh",
        ],
        "prefixes": [
            # The definitions themselves: the asset groups and checks are read from them in place.
            "platforms/foundation-platform/definitions/",
            # The data contracts: their machine rules are asset checks, read in place (root ADR-0609 §2).
            "platforms/foundation-platform/contracts/data/",
            "platforms/foundation-platform/orchestration/dagster/",
            "platforms/foundation-platform/orchestration/airflow/",
            "platforms/foundation-platform/orchestration/tests/fixtures/",
        ],
    },
}

# The jobs `--skipped-jobs` may name besides the gates (root ADR-0324). Each has no work when:
# rust-quality and postgres-integration: the change reaches no crate (`change_scope.py crates`);
# suites: it selects no Python or Node suite (`change_scope.py suites`); supply-chain: it changes
# no manifest, lock, cargo-deny policy or pinned tool (SUPPLY_CHAIN_RULE).
CRATE_JOBS = ("rust-quality", "postgres-integration")
SUITE_JOB = "suites"
SUPPLY_CHAIN_JOB = "supply-chain"
# Root ADR-0345: the release build as a dry run (no attestation, no push). It has work exactly when
# merging would give main a release build: the release workflow's own scope (root ADR-0309,
# tools/ci/change-scope.json), asked of the same change. It runs only when someone starts Foundation
# CI by hand on a branch (workflow_dispatch); a push to main and the nightly run leave it to the
# release workflow, which builds main for real.
# 2026-10-29: #939 compiled in a file the publisher image lacked; every pull request passed and
# every release build on main failed for 11 hours.
# Root ADR-0580 revision 2026-11-25 (owner): the merge queue no longer runs it. It was the longest
# job of every queue run (25 green runs on 2026-11-24: median 1,053 s, the six slowest 2,340-3,312 s,
# up to 49 minutes of a 50-minute run) while each entry waited on it, and the queue builds few
# entries at once. A change that breaks the release now fails main's release build, which stops the
# deploy and raises FoundationReleaseMissing (root ADR-0345 §4) instead of dropping the entry.
RELEASE_JOB = "release-image"
RELEASE_WORKFLOW = "foundation-release-build.yml"
RELEASE_EVENTS = frozenset({"workflow_dispatch"})
# The AWS images as a check run (scripts/deploy/aws-images-build.py --check-only): the arm64 builds from main's cache
# read-only and the same image checks, nothing pushed. On a pull request whose change reaches what those images are
# built from (AWS_IMAGES_RULE), and by hand; never in the merge queue (coordinator 2026-12-02, owner's queue time,
# root ADR-0580). 2026-12-02: release 092c53bf's maintenance check failed on main, where these checks ran alone, and
# no release reached AWS until the fix. A change to the publisher's crates outside its service directory is still
# checked by main's release build only.
AWS_IMAGES_JOB = "aws-images"
AWS_IMAGES_EVENTS = frozenset({"pull_request", "workflow_dispatch"})
AWS_IMAGES_RULE = {
    "exact": [
        "scripts/deploy/aws-images-build.py",
        "scripts/deploy/foundation-release-build.py",
        "scripts/deploy/foundation-release-admission.py",
        "platforms/foundation-platform/config/aws-platform.contract.json",
        "platforms/foundation-platform/infra/lakehouse/contracts/duckdb-extensions.contract.json",
        "platforms/foundation-platform/services/foundation-api/Dockerfile",
        # The service images (aws-images-build.py SERVICE_IMAGES, W130).
        "consoles/dawneer/Dockerfile",
        "platforms/identity-platform/services/identity-api/Dockerfile",
        "platforms/identity-platform/docker-compose.yml",
    ],
    "prefixes": [
        "platforms/foundation-platform/orchestration/dagster/",
        "platforms/foundation-platform/services/foundation-outbox-publisher/",
    ],
}
WORKSPACE = "platforms/foundation-platform"
# What cargo-deny and the SBOM read, besides every Cargo.toml of the workspace and any lock (run
# all). Advisories change without a commit: the nightly full run and dependency-advisories.yml.
SUPPLY_CHAIN_RULE = {
    "exact": [
        "deny.toml",
        "tools/cargo-deny.env",
        "tools/syft.env",
    ],
    "prefixes": ["tools/xtask/"],
}

# Independent witnesses are regression guards, not a second matcher. Every
# category must retain at least one concrete path whose removal from RULES makes
# validation fail before any CI decision is emitted.
REQUIRED_WITNESSES = {
    "boundary-slice": {
        "tile harness": "scripts/tiles/boundary-slice-proof.sh",
        "serving schema": "platforms/foundation-platform/migrations/20260819030646_project_industrial_complex_boundaries_into_postgis.sql",
        "publisher": "platforms/foundation-platform/services/foundation-outbox-publisher/src/industrial_complex_boundary_static_release_publish.rs",
        "object storage": "platforms/foundation-platform/crates/foundation-outbox/src/object_storage/file.rs",
        "tile domain": "platforms/foundation-platform/crates/catalog/catalog-domain/src/vector_tile.rs",
        "R2 key layout": "platforms/foundation-platform/crates/publisher/foundation-publisher-core/src/r2_layout.rs",
    },
    "compose-smoke": {
        "compose definition": "platforms/foundation-platform/docker-compose.yml",
        "build context": "platforms/foundation-platform/.dockerignore",
        "bootstrap contract": "platforms/foundation-platform/infra/compose/bootstrap-foundation.sql",
        "migration": "platforms/foundation-platform/migrations/20260719000001_foundation_platform_schema.sql",
        "service image": "platforms/foundation-platform/services/foundation-api/Dockerfile",
    },
    "spark-runtime": {
        "runner": "scripts/verify/foundation-spark-runtime.sh",
        "file runner": "scripts/verify/foundation-spark-runtime-files.sh",
        "image": "platforms/foundation-platform/compose.lakehouse.yml",
        "engine versions": "platforms/foundation-platform/infra/lakehouse/contracts/lakehouse-engine.contract.json",
        "Iceberg commit test": "platforms/foundation-platform/infra/lakehouse/spark/tests/test_gold_rebuild_iceberg.py",
        "job": "platforms/foundation-platform/infra/lakehouse/spark/jobs/gold_rebuild.py",
    },
    "static-release-toolchain-windows": {
        "tool contract": "platforms/foundation-platform/config/static-release-toolchain.contract.json",
        "installer": "scripts/tiles/static_release_toolchain_contract.py",
        "embedded verifier": "platforms/foundation-platform/crates/publisher/foundation-publisher-tiles/src/static_release_toolchain.rs",
        "command entrypoint": "platforms/foundation-platform/services/foundation-outbox-publisher/src/main.rs",
        "Windows gate entrypoint": "platforms/foundation-platform/crates/publisher/foundation-publisher-tiles/src/bin/verify-static-release-toolchain.rs",
    },
    "dagster-observe": {
        "runner": "scripts/verify/foundation-dagster-observe.sh",
        "image": "platforms/foundation-platform/orchestration/dagster/Dockerfile",
        "lock": "platforms/foundation-platform/orchestration/dagster/requirements.txt",
        "job list": "platforms/foundation-platform/orchestration/jobs.v1.json",
        "pipeline graph": "platforms/foundation-platform/docs/catalog/pipeline-graph.v1.json",
        "parity test": "platforms/foundation-platform/orchestration/tests/test_dagster_observe.py",
    },
}


def normalize_path(raw_path: str) -> str:
    normalized = raw_path.replace("\\", "/").removeprefix("./")
    path = PurePosixPath(normalized)
    if not normalized or path.is_absolute() or ".." in path.parts:
        raise ValueError(f"changed path must be repository-relative: {raw_path!r}")
    return path.as_posix()


def _matches_rule(path: str, rule: Mapping[str, list[str]]) -> bool:
    return path in rule.get("exact", ()) or any(
        path.startswith(prefix) for prefix in rule.get("prefixes", ())
    )


def _runs_all(path: str) -> bool:
    return path in RUN_ALL_RULE["exact"] or PurePosixPath(path).name in RUN_ALL_RULE["basenames"]


def validate_rules(rules: Mapping[str, Mapping[str, list[str]]] = RULES) -> None:
    if set(rules) != set(GATES):
        raise ValueError(f"gate set drift: expected {sorted(GATES)}, got {sorted(rules)}")
    for gate, rule in rules.items():
        for kind in ("exact", "prefixes"):
            routes = rule.get(kind)
            if not routes or len(routes) != len(set(routes)):
                raise ValueError(f"{gate}.{kind} must be non-empty and duplicate-free")
            for route in routes:
                route_without_separator = route.removesuffix("/")
                normalized = normalize_path(route_without_separator)
                canonical = f"{normalized}/" if kind == "prefixes" else normalized
                if canonical != route:
                    raise ValueError(f"noncanonical route in {gate}.{kind}: {route!r}")
        for label, witness in REQUIRED_WITNESSES[gate].items():
            if not _matches_rule(witness, rule):
                raise ValueError(
                    f"required witness is not covered: gate={gate} category={label} path={witness}"
                )


def classify_paths(
    paths: Iterable[str], rules: Mapping[str, Mapping[str, list[str]]] = RULES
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
    # A definition change is a change of every artifact it generates (root ADR-0418).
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
    """The gates the changed paths call for, before any is left to the merge queue."""
    validate_rules()
    if not comparable(event_name, base, head):
        return set(GATES)
    changed = set(paths) if paths is not None else git_changed_paths(repository or Path.cwd(), base, head)
    return classify_paths(changed)


def deferred_gates(event_name: str, path_selected: set[str], paths: Iterable[str] | None) -> set[str]:
    """The path-selected gates a pull request leaves to the merge queue (root ADR-0199): all but those of
    PULL_REQUEST_GATES a path of their own rule selects. Unknown paths: all."""
    if event_name != "pull_request":
        return set()
    own = {
        gate
        for gate in PULL_REQUEST_GATES
        if any(_matches_rule(normalize_path(path), RULES[gate]) for path in paths or ())
    }
    return path_selected - own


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
    return by_path - deferred_gates(event_name, by_path, paths)


def deferral_warning(gate: str) -> str:
    """A workflow annotation, so the pull request page says the gate did not run here."""
    return (
        f"::warning title={gate} deferred to the merge queue::This pull request changes inputs of "
        f"{gate}, which pull requests leave to the merge queue (root ADR-0199, ADR-0580). It has not run on "
        "this pull request; the merge group runs it before anything reaches main."
    )


def supply_chain_selected(paths: Iterable[str] | None, crates_all: bool) -> bool:
    if paths is None or crates_all:
        return True
    for raw in paths:
        path = normalize_path(raw)
        if _runs_all(path) or _matches_rule(path, SUPPLY_CHAIN_RULE):
            return True
        if path.startswith(f"{WORKSPACE}/") and PurePosixPath(path).name == "Cargo.toml":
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
    sys.path.insert(0, str(Path(__file__).resolve().parent))
    import change_scope

    run, _ = change_scope.decide(
        change_scope.load_contract(), RELEASE_WORKFLOW, event_name, None if paths is None else set(paths)
    )
    return run


def skipped_jobs(
    *, selected: set[str], paths: Iterable[str] | None, crates_answer: str, suites_answer: str,
    event_name: str,
) -> list[str]:
    """The Foundation CI jobs with no work (root ADR-0324), from the gate selection and the crate
    and suite selectors' answers. An empty (unreadable) answer skips none of its jobs."""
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
        skipped.update(PULL_REQUEST_LEAVES)
    return sorted(skipped)


def left_to_the_queue(*, paths: Iterable[str] | None, crates_answer: str, suites_answer: str) -> list[str]:
    """The jobs of PULL_REQUEST_LEAVES this pull request would have run: what the merge group runs."""
    in_queue = skipped_jobs(
        selected=set(GATES), paths=paths, crates_answer=crates_answer, suites_answer=suites_answer,
        event_name="merge_group",
    )
    return [job for job in PULL_REQUEST_LEAVES if job not in in_queue]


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
            # Nothing is known about the change: every gate is taken as selected. A pull request
            # still leaves them to the merge queue, as it leaves Postgres integration.
            print(f"foundation-ci-scope: git comparison unavailable, every gate is selected: {error}", file=sys.stderr)
            paths, by_path = None, set(GATES)
            selected = by_path - deferred_gates(args.event_name, by_path, paths)
        crates_answer, suites_answer = _selector("crates"), _selector("suites")
        skipped = skipped_jobs(
            selected=selected, paths=paths, crates_answer=crates_answer, suites_answer=suites_answer,
            event_name=args.event_name,
        )
        if args.event_name == "pull_request":
            # The gate jobs no longer start on a pull request, so their own warning (`--gate`) is
            # never printed there: the scope job says what the merge group will run.
            left = sorted(deferred_gates(args.event_name, by_path, paths))
            left += left_to_the_queue(paths=paths, crates_answer=crates_answer, suites_answer=suites_answer)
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
    import change_scope

    args.event_name, args.base = change_scope.presubmit(
        args.event_name, args.base, args.head, os.environ.get("GITHUB_REF", ""), args.repository
    )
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
        deferred = deferred_gates(args.event_name, by_path, paths)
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
                "deferred_to_merge_queue": sorted(deferred),
                "fallback_reason": fallback_reason,
            },
            ensure_ascii=False,
            sort_keys=True,
        )
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
