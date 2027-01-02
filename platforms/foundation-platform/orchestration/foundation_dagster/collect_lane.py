"""A collector on AWS, with no host under it: the one engine every lane runs.

The lanes are the contract's (config/aws-platform.contract.json, collect.lanes): a job of the job list
(orchestration/jobs.v1.json `aws_jobs`, same id; SSOT 19 deleted the host's list with the host), the publisher command it runs, its env prefix, its beat (how often it
starts, schedule.py), its size class, its hand-over kind and its scope. lanes.py makes one asset per lane from
this module; nothing here names a lane. For a run:

1. When: at its beat (schedule.py places the time), only when no run of it is in progress.
2. Its lakehouse access, from the credential vendor (infra/aws/r2-vend) through the lane's own alias under the
   lane's own role, with the run's id: object read-write on its write prefixes and its state prefix (and read-only
   on its read prefixes), with an expiration. Step one: a collector commits as it goes and stops
   and resumes safely, so the credentials are not renewed; a run past the lifetime loses its last request and the
   next beat goes on. Before the owner has placed the token the vendor answers inert.
3. Its source keys (contract collect.source_secrets) from Secrets Manager under its own role; its database is the
   foundation runtime role on RDS (the Bronze ledger).
4. Its state, one R2 object per run (contract collect.state_reason): the newest <state>/<lane>/aws/ object, or with
   none the newest <state>/<lane>/host/ object the host copy wrote. With neither it asks its source nothing.
5. The publisher's command, one subprocess in the run's temporary directory, launched by Dagster Pipes
   (lanes.py: PipesSubprocessClient, W119c): its output goes to the run's log stream, and it reports its
   outcome, what it waits for and its run summary as Pipes messages (foundation_publisher_core::pipes), which decide
   its outcome. Then the state goes back as a new object, also when the
   command failed or the run was stopped (the client forwards the stop to the command, which ends, before this
   module's own stop): what it asked and counted is spent either way.

A lane that is not ready (vendor inert, a source key not placed, no state to start from, its catalog client not
placed, or a command that reports itself not ready) asks nothing and says which; lanes.py turns that into a
failing readiness check. This module is plain Python: the launcher, Dagster's, is handed in.

A lane that states `state: ledger` keeps no state object either: what it has done is in the Bronze ledger and the
objects it wrote (the V-World parcel edition lane: the editions it accepted under the source contract's
accepted_editions.prefix), so it starts from those, never from a host state object.

A source key slot may hold several values (contract collect.source_secret_fields: the V-World login's username and
password): base64 of one JSON object, whose fields go to the environment names the contract gives them.

A lane whose job reads or writes a table of the Lakekeeper catalog (config/lakekeeper-declaration.v1.json,
generated from the pipeline graph) also gets its own catalog client: the Cognito app client of its principal, from
the SSM parameters `/<catalog>/principal/<lane>/...` whose secret its role alone may decrypt, with the catalog's
address `/<catalog>/catalog/...`, all six in one GetParameters (infra/aws-lakekeeper/parameters.tf, W128 L2). A lane that states `state: table` keeps no state object: what
it owes is that table.

A load lane's tables are held to their data contracts after each materialization: contract_judge.py's
evaluation of the rules contract_rules.py reads, through the lane's
catalog client and the publisher's `lakehouse-query` (contract_checks). lanes.py declares one blocking check per
rule, so a failure fails the run and reaches the alarm channel (alerts.py).
"""

import base64
import binascii
import datetime
import functools
import gzip
import hashlib
import importlib
import io
import json
import operator
import os
import pathlib
import pickle
import re
import shlex
import subprocess
import sys
import tarfile
import tempfile
import typing
import urllib.parse

# The shared redaction of what a subprocess printed (orchestration/redaction/redact.py, W130).
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[1] / "redaction"))
from redact import redact  # noqa: E402

# Each lane's Rust version, beside this file.
from foundation_dagster import catalog_tokens  # noqa: E402
from foundation_dagster import code_versions  # noqa: E402
from foundation_dagster import credential_profiles  # noqa: E402
from foundation_dagster import run_usage  # noqa: E402
from foundation_dagster.step_failures import (  # noqa: E402, F401 (the lanes' name for each)
    BLOCKED_TAG, NO_RUN_RETRY, OOM_KILLED, PLAN_TAG, REFUSED_EXIT, STOPPED, deterministic_failure, met_again, no_run_retry,
    retried_in_run, step_retry, tell_blocked)

PLATFORM_ROOT = pathlib.Path(__file__).resolve().parents[2]
ENV_NAMING = PLATFORM_ROOT / "config" / "environment-variable-naming.contract.json"


@functools.cache
def _declared_env_names() -> frozenset[str]:
    declared = json.loads(ENV_NAMING.read_text(encoding="utf-8"))["declared_names"]
    return frozenset(declared["names"]) | frozenset(declared["prefixes"])


def env_name(short: str) -> str:
    """The FOUNDATION_PLATFORM_ name the Rust readers know as settings::names::<short> — from the
    one declared list (SSOT item 16); a name the list does not hold is refused, not made up."""
    name = f"FOUNDATION_PLATFORM_{short}"
    if name not in _declared_env_names():
        raise KeyError(f"{name} is not in {ENV_NAMING.name} declared_names")
    return name


# The environment variable a run's command reads its lane's code version from.
CODE_VERSION_ENV = env_name("CODE_VERSION")
CONTRACT = PLATFORM_ROOT / "config" / "aws-platform.contract.json"
JOBS = PLATFORM_ROOT / "orchestration" / "jobs.v1.json"
GRAPH = PLATFORM_ROOT / "docs" / "catalog" / "pipeline-graph.v1.json"
LAKEHOUSE_CONTRACTS = PLATFORM_ROOT / "contracts" / "lakehouse"
# What the Lakekeeper catalog holds and which lane holds which grant (generated), and the catalog's
# production contract (its name names the principal slots).
LAKEKEEPER = PLATFORM_ROOT / "config" / "lakekeeper-declaration.v1.json"
FOLDERS = PLATFORM_ROOT / code_versions.FOLDERS  # the lanes the dataset folders make (generated)
LANE_PREFIXES = PLATFORM_ROOT / "config" / "collect-lane-prefixes.v1.json"  # each lane's R2 prefixes (generated)
LAKEKEEPER_CONTRACT = PLATFORM_ROOT / "config" / "lakekeeper-prod.contract.json"
CONTRACTS = PLATFORM_ROOT / "generated" / "data-contracts"
SERVING_EDITION = "serving/edition.json"  # names the files of every dataset an edition has (foundation-serving-files)
PUBLISHER = "foundation-outbox-publisher"
MATERIALIZES = "changed"
# WAITING: an input is not there yet (pipes::not_ready); HELD: a current table a build reads is not built
WAITING, HELD, CURRENT_TABLE_UNBUILT = "waiting", "held", "current_table_unbuilt"  # the last: a held summary's why
# By table, what Bronze holds newer than the newest edition a load could read (silver_refresh.rs `left_out`: an edition
# short of a file, a file its export refused), and a materialization's word for it.
LEFT_OUT = "left_out"
QUIET = ("unchanged", WAITING, "skipped", HELD)
# Labels of a run (the UI filters by them); the run queue limits by neither.
KIND_TAG = "perfectory-platform/kind"
LANE_TAG = "perfectory-platform/lane"
# A run a person launched (prod_check launch-run): the day's limit on a whole lane counts it, and its failure is always told.
LAUNCHED_BY = {"key": "perfectory-platform/launched-by", "value": "launch-run"}
OVERLAP = "overlap"
# A source with no host copy (owner 2026-11-28, the data.go.kr RTMS lane): AWS only, from empty state at first.
NONE = "none"
# The publisher's SDK runs `<this file> credential-process <job> <run> writer` for fresh keys (AWS credential_process)
# and again before they expire: one platform time limit for every lane, however long its run
# (owner 2026-11-26; W101c 2026-11-27: onbid's first AWS run took 2 h 12 min and outlived its 1 h key).
CREDENTIAL_PROCESS = "credential-process"
CREDENTIAL_PROCESS_ENV = env_name("LAKEHOUSE_WRITER_CREDENTIAL_PROCESS")
# The reader pair's command (W109g): a read-only pair is renewed as the writer is, or a run longer than its lifetime fails
# its next read (2026-12-02 00:23Z, the ILIS rebuild's fifth pass). The publisher refuses one without it
# (lakehouse_catalog::refuse_static_keys).
READER_CREDENTIAL_PROCESS_ENV = env_name("LAKEHOUSE_READER_CREDENTIAL_PROCESS")
READER_PROFILE_ENV = env_name("LAKEHOUSE_READER_CREDENTIAL_PROFILE")  # credential_profiles: DuckDB's name for it
CREDENTIAL_ROLES = ("writer", "reader", "tile_writer", "tile_reader")
# A lane's pairs on the tile derivatives bucket (the vendor's `tile_derivatives`)
# and the names the publisher reads them by (tile_derivative_object_storage.rs).
TILE_ROLES = {"tile_writer": "writer", "tile_reader": "reader"}
TILE_RELEASE_ROOT = "gold/vector-tiles/releases"
R2_CONNECTIONS = PLATFORM_ROOT / "config" / "r2-connections.contract.json"
# What starts a lane (its job's started_by): its inputs, a Silver or Gold load (eager() on the lanes that produce
# them); or a person alone (HAND: launch-run, checks.launch.lanes), no condition or sensor asking for it.
INPUTS, HAND = "inputs", "hand"
# A lane whose state is its table in the catalog, or the Bronze ledger and the objects it wrote: no state object is
# restored or saved.
TABLE_STATE, LEDGER_STATE = "table", "ledger"
NO_STATE_OBJECT = (TABLE_STATE, LEDGER_STATE)
# A command that asked nothing because what it needs is not there yet (`foundation-job-not-ready <what>`).


def contract(job_list=None):
    """The platform contract, each lane with its job's started_by, what its commands are and its generated prefixes (SSOT 5, 35).
    Read once a process; each caller's is a copy of its own to change."""
    return pickle.loads(_contract()) if job_list is None else _contract_of(job_list)


@functools.cache
def _contract():
    return pickle.dumps(_contract_of(None))


def _contract_of(job_list):
    platform, folders, generated = (json.loads(path.read_text(encoding="utf-8")) for path in (CONTRACT, FOLDERS, LANE_PREFIXES))
    platform["collect"]["lanes"] = {**folders["lanes"], **platform["collect"]["lanes"]}
    started = {entry["id"]: entry.get("started_by") for entry in all_jobs(job_list)}
    commands = platform["collect"]["commands"]
    for job_id, lane in platform["collect"]["lanes"].items():
        if started.get(job_id) is not None:
            lane["started_by"] = started[job_id]
        runs = [lane["command"], *([lane["files"]["command"]] if "files" in lane else [])]
        if unsaid := [command for command in runs if command not in commands]:
            raise KeyError(f"lane {job_id}: collect.commands does not say what {', '.join(unsaid)} is")
        lane["env_prefix"] = commands[lane["command"]]["env_prefix"]
        lane["opens_database"] = any(commands[command]["opens_database"] for command in runs)
        lane.update(generated["lanes"][job_id])
    return _beside("schedule").resolve(platform, contract_value)


def jobs():
    return json.loads(JOBS.read_text(encoding="utf-8"))


def all_jobs(job_list=None):
    """Every job: each an AWS lane's (`aws_jobs`; SSOT 19)."""
    return (job_list or _read_json(JOBS)).get("aws_jobs", [])


def job(job_id, job_list=None):
    """The job list's entry for `job_id`."""
    return next(entry for entry in all_jobs(job_list) if entry["id"] == job_id)


# What a job's DuckDB stage holds on disk (its definition's disk_max).
DISK_MAX_ENV = env_name("DUCKDB_DISK_MAX_BYTES")
DISK_SIZE = re.compile(r"([0-9]+)([KMG])")
DISK_UNITS = {"K": 1 << 10, "M": 1 << 20, "G": 1 << 30}


def disk_environment(job_id, job_list=None):
    """The disk the job declares its DuckDB stage holds, in bytes: on the task's own disk the stage spills into what is
    free past it (duckdb_parquet_stage::DISK_SHARE). None when it declares none."""
    declared = job(job_id, job_list).get("disk_max")
    if declared is None:
        return {}
    size = DISK_SIZE.fullmatch(declared)
    if size is None:
        raise ValueError(f"{job_id}'s disk_max {declared!r} is not a size like 512M or 4G")
    return {DISK_MAX_ENV: str(int(size.group(1)) * DISK_UNITS[size.group(2)])}


def description(job_id, lane, job_list=None):
    """What the lane does: its job's description."""
    return job(job_id, job_list)["description"]


def _beside(module):
    """A module of this package's (job_code_version), imported by name."""
    return importlib.import_module(f"{__package__ or 'foundation_dagster'}.{module}")


def lanes_here(platform=None):
    """{job id: lane} of the lanes that run: every lane but one the contract pauses (`paused`, with its
    `paused_reason`: onbid's lane was paused for the Bronze epoch)."""
    platform = platform or contract()
    return {job_id: lane for job_id, lane in platform["collect"]["lanes"].items() if not lane.get("paused")}


def runs_nowhere(platform=None, job_list=None):
    """The jobs no lane runs, each with why: no lane, or a lane paused without its `paused_reason` (SSOT 19: every job is
    an AWS lane's). A contract test, so a PR that leaves one is refused."""
    platform = platform or contract()
    job_list = job_list or jobs()
    lanes = platform["collect"]["lanes"]
    nowhere = {}
    for entry in all_jobs(job_list):
        lane = lanes.get(entry["id"])
        if lane is None:
            nowhere[entry["id"]] = "no AWS lane"
        elif lane.get("paused") and not str(lane.get("paused_reason", "")).strip():
            nowhere[entry["id"]] = "paused with no paused_reason"
    return nowhere


def bronze_slugs(entry, edges, node_id, end):
    """The Bronze source slugs `entry`'s edges name where they meet node `node_id` at `end` ("to": what it lands into a
    source group, "from": what it reads from one), as their `source_slugs`; None when one of them names none or none
    of its edges is there: then it may be any of the group's (W101c 2026-12-02)."""
    found, there = set(), False
    for edge_id in entry.get("pipeline_graph_edges", []):
        edge = edges.get(edge_id)
        if edge is None or edge[end] != node_id:
            continue
        there = True
        if not edge.get("source_slugs"):
            return None
        found.update(edge["source_slugs"])
    return found if there else None


def feeds_through(producer, reader, edges, kinds, shared):
    """Whether `producer` writes what `reader` reads at one of the `shared` nodes: any node but a source group, or a
    source group where the Bronze slugs the two name meet (a collector that lands only the parcel edition does not
    feed a load of the group's other files; W121 and W101c 2026-12-02). An edge that names no slugs meets any."""
    for node_id in shared:
        if kinds.get(node_id) != "source_group":
            return True
        landed, read = bronze_slugs(producer, edges, node_id, "to"), bronze_slugs(reader, edges, node_id, "from")
        if landed is None or read is None or landed & read:
            return True
    return False


def resolve(document, pointer):
    """The value at JSON pointer `pointer` ("/a/b") in `document` (job_code_version.resolve, the one reader)."""
    return _beside("job_code_version").resolve(document, pointer)


def started_by_inputs(lane):
    """Whether the lane is a load that starts on its inputs (eager), not at a beat."""
    return lane.get("started_by") == INPUTS


def builds(lane):
    """Whether the lane builds data from what was collected: what the contract's pause (dagster.automation.paused) and the
    owner's approved rebuilds hold. A lane that asks a provider goes on under both, since what a provider takes down
    meanwhile is never had; so does a backup (`management`)."""
    return started_by_inputs(lane) and not lane.get("management")


def code_version(lane, rebuild=None):
    """The lane's Dagster code version: the version of the Rust its command runs (code_versions.of: its
    entry modules' code and the CODE_VERSION its shared modules declare, baked by the release image) with the digest of
    its platform_files and the modules they import (job_code_version.lane_version). A table's asset counts its declared rebuild (`rebuild`, its id in
    rebuilds()): the apply that makes the table again, empty, gives its asset a new version, so Dagster runs the lane for
    it, which loads it from Bronze."""
    data = files_version(lane.get("platform_files", {}).values())
    version = hashlib.sha256(f"{code_versions.of(lane)}\n{data or ''}".encode()).hexdigest()
    if rebuild is None:
        return version
    return hashlib.sha256(f"{version}\nrebuild {rebuild}".encode()).hexdigest()


def files_version(files):
    """The digest of `files` (platform-relative) and the modules they import (job_code_version.lane_version); None for
    none."""
    return _beside("job_code_version").lane_version(sorted(files), PLATFORM_ROOT)


@functools.cache
def rebuilds():
    """{table: id} of the declared rebuilds (config/lakekeeper-prod.contract.json reconciler.rebuild): the reconciler
    starts each on a branch of the table in the apply that declares it, `main` left as readers read it
    (lakehouse_catalog_reconcile.rs)."""
    return json.loads(LAKEKEEPER_CONTRACT.read_text(encoding="utf-8"))["reconciler"].get("rebuild", {})


# The declared rebuilds a lane's run writes, as `<table>=<branch>` pairs (lakehouse-infrastructure rebuild.rs
# REBUILD_BRANCHES_ENV): the run sees each branch as the table's `main` and writes it, and its contract step publishes
# it when the contract passes (settle_candidates).
REBUILD_BRANCHES_ENV = env_name("LAKEHOUSE_REBUILD_BRANCHES")


def rebuild_branch(rebuild_id):
    """The branch rebuild `rebuild_id` is built on (rebuild.rs rebuild_branch)."""
    return f"rebuild-{rebuild_id}"


def rebuild_branches(job_id, declaration=None):
    """{table: branch} of the declared rebuilds of the tables lane `job_id` writes (its write grants: one writer each)."""
    written = set((declaration or lakekeeper_declaration())["lanes"].get(job_id, {}).get("write", []))
    return {table: rebuild_branch(rebuild_id) for table, rebuild_id in sorted(rebuilds().items()) if table in written}


def rebuild_setting(job_id, declaration=None):
    """The value of REBUILD_BRANCHES_ENV for lane `job_id`'s run: its rebuilds, or NO_TABLES."""
    return ",".join(f"{table}={branch}" for table, branch in rebuild_branches(job_id, declaration).items()) or NO_TABLES


# The candidates a load's run writes, as `<table>=<branch>` pairs (lakehouse-infrastructure candidate.rs
# CANDIDATE_BRANCHES_ENV): its rows stand on each branch until its contract step has judged them, and become each
# table's `main`, or none does (settle_candidates).
CANDIDATE_BRANCHES_ENV = env_name("LAKEHOUSE_CANDIDATE_BRANCHES")


def judged_tables(job_id, lane, declaration=None):
    """The tables lane `job_id` writes that its contract step judges: those of a load with a data contract (a current
    table, <table>__current, has none: its parent's is judged)."""
    if not started_by_inputs(lane):
        return []
    from foundation_dagster import contract_rules

    rules = contract_rules.contract_rules(CONTRACTS)
    return [table for table in (declaration or lakekeeper_declaration())["lanes"].get(job_id, {}).get("write", [])
            if table in rules]


def candidate_setting(job_id, root_run_id, declaration=None):
    """The value of CANDIDATE_BRANCHES_ENV for a run of lane `job_id`: a branch of each table its contract step judges,
    named by the first run of its group (`root_run_id`), so Dagster's retry of a run whose worker died goes on where it
    stopped and any other run starts from `main`."""
    return ",".join(f"{table}=candidate-{root_run_id}" for table in judged_tables(
        job_id, contract()["collect"]["lanes"][job_id], declaration)) or NO_TABLES


# A lane by edition's two steps before its own job (edition_lane.py), and an edition's name, its partition there: its
# vintage, and for daily changes laid on one the last day and how many files up to it (silver_refresh land.rs `change_releases`). Here, for prod-check launches them where Dagster is not installed.
EDITIONS, EXPORTS = "editions", "exports"
EDITION = re.compile(r"\d{8}(n\d{8}n\d{5})?\Z")


def by_edition(lane):
    """Whether the lane's source comes in editions it exports in partitions (contract `editions`)."""
    return bool(lane.get("editions"))


def asset_code_version(lane, key):
    """The code version of the lane's asset `key` (its path: the catalog, then the table): the lane's and, for a table, its declared rebuild's (code_version); of a document's section, that of its own folder, and of a table of a run of several that of its own source (code_versions.specs). The asset's spec and the judgment of a rebuild
    (code_change.environment) both take it from here, so the version a run materializes under is the one the next run
    compares with: one version of a rebuilt table, not two that differ on every run (W121g)."""
    if "sections" in lane:
        return code_version({**lane, "section": key.path[-1]})
    table = ".".join(key.path[1:]) if key.path[0] == "iceberg" else None
    # A table and the one of its current rows are written together, from the one source.
    own = {"table": table.removesuffix("__current")} if table and code_versions.by_table(lane) else {}
    return code_version({**lane, **own}, rebuilds().get(table))


# The run's list of tables: its job's entry of the generated job-tables.v1.json (both ends of
# its edges that are tables). The publisher refuses a table outside it at the catalog's table load and at DuckDB's
# relation helpers (lakehouse-infrastructure AllowedTables), so a read the graph does not declare fails its first run.
ALLOWED_TABLES_ENV = env_name("LAKEHOUSE_TABLES")
# The list that names no table (lakehouse-infrastructure allowed_tables.rs NO_TABLES): a setting is never blank.
NO_TABLES = "none"
JOB_TABLES = PLATFORM_ROOT / "orchestration" / "job-tables.v1.json"


@functools.cache
def _job_tables():
    return json.loads(JOB_TABLES.read_text(encoding="utf-8"))["jobs"]


def job_tables(job_id):
    """The tables lane `job_id`'s run may touch (its job's entry, host or AWS-only): always a list."""
    return list(_job_tables().get(job_id, []))


def tables_setting(job_id):
    """The value of ALLOWED_TABLES_ENV for lane `job_id`'s run: its tables, or NO_TABLES."""
    return ",".join(job_tables(job_id)) or NO_TABLES


def unblank(env):
    """`env`, refused when one of the platform's settings in it is blank. The publisher refuses a blank setting,
    so a blank one here is this generator's error, named before the run starts."""
    blank = sorted(name for name, value in env.items() if name.startswith("FOUNDATION_") and not str(value or "").strip())
    if blank:
        raise ValueError(f"blank settings for the publisher: {blank}")
    return env


def producers(job_id, platform=None, job_list=None, declaration=None):
    """The lanes here whose runs produce an input of lane `job_id`: the collectors whose jobs' edges end at a node one
    of its edges starts from, at a source group
    only where the Bronze slugs their edges name meet (feeds_through), or that write a Bronze prefix it reads
    (contract `write_prefixes` and `read_prefixes`: the graph draws a source's Bronze and its Silver as one node, so a
    load and its own collector carry the same edge and the graph alone named no producer of
    legal_dong_code_snapshot_silver, nor the own collector of three more loads; W147, 2026-12-16); the loads here that
    write files of an edition (SERVING_EDITION) it reads, as the lane that puts one in service does; and the loads here
    that write a table it reads as an input (input_tables; the declaration's write grants are each table's one owner),
    so a load starts after the load it reads, not beside it (W135, coordinator 2026-12-09)."""
    platform = platform or contract()
    job_list = job_list or jobs()
    graph = pipeline_graph()
    edges = {edge["id"]: edge for edge in graph["edges"]}
    kinds = {node["id"]: node["type"] for node in graph["nodes"]}
    by_id = {entry["id"]: entry for entry in all_jobs(job_list)}
    inputs = {edge["from"] for edge in carried_edges(by_id[job_id], edges)}
    here = lanes_here(platform)

    def feeds(other):
        shared = {edge["to"] for edge in carried_edges(by_id[other], edges)} & inputs
        return bool(shared) and feeds_through(by_id[other], by_id[job_id], edges, kinds, shared)

    reads = platform["collect"]["lanes"].get(job_id, {}).get("read_prefixes", [])

    def writes_what_it_reads(other):
        writes = here[other].get("write_prefixes", [])
        return (not started_by_inputs(here[other]) or SERVING_EDITION in writes) and any(
            read.startswith(write) or write.startswith(read) for read in reads for write in writes)

    before = {other for other in here if other != job_id and other in by_id
              and (writes_what_it_reads(other) or not started_by_inputs(here[other]) and feeds(other))}
    if job_id not in here:
        return sorted(before)
    declaration = declaration or lakekeeper_declaration()
    owners = table_owners(here, declaration)
    loads = {owners[table] for table in input_tables(job_id, here[job_id], declaration, job_list)
             if owners.get(table, job_id) != job_id}
    return sorted(before | loads)


def bronze_read(job_id, other, platform=None):
    """The Bronze sources lane `other` lands that lane `job_id` reads, by the prefixes each is granted (the contract's
    `write_prefixes` and `read_prefixes`): a run reads no other. None when `job_id` is granted no prefix, so what it reads
    of them is not known."""
    lanes = (platform or contract())["collect"]["lanes"]
    reads = lanes[job_id].get("read_prefixes", [])
    if not reads:
        return None
    return [source for source in bronze_written(lanes[other])
            if any(f"{source}/".startswith(read) or read.startswith(f"{source}/") for read in reads)]


def bronze_written(lane):
    """The Bronze sources a lane lands, as the first two parts of their objects' keys (`bronze/source=<slug>`)."""
    return sorted(prefix.rstrip("/") for prefix in lane.get("write_prefixes", []) if prefix.startswith("bronze/source="))


# An edge the graph has switched off (its `status`, as scripts/catalog/declared_definitions.py DISABLED): its code
# does not run, so it feeds nothing (coordinator 2026-12-10, W134).
DISABLED_EDGE = "disabled"


def carried_edges(job, edges):
    """The edges `job` carries that run: those the graph has, but not one it switched off (DISABLED_EDGE)."""
    return [edges[edge] for edge in job["pipeline_graph_edges"]
            if edge in edges and edges[edge].get("status") != DISABLED_EDGE]


# What the pipeline graph calls a section of the land document, before its name (declared_definitions section_definitions).
SECTION_NODE = "parcel-section-"


def sections(job_id, lane, job_list=None):
    """{section: the tables it reads} of a lane that makes the sections of a document (contract `sections`, their folder
    under datasets/), each an asset of its own, from the edges its job carries into it; {} of any other lane."""
    if "sections" not in lane:
        return {}
    graph, found = pipeline_graph(), {}
    tables = {node["id"]: node.get("table_name") for node in graph["nodes"]}
    for edge in carried_edges(job(job_id, job_list), {edge["id"]: edge for edge in graph["edges"]}):
        if edge["to"].startswith(SECTION_NODE):
            name = edge["to"].removeprefix(SECTION_NODE).replace("-", "_")
            found.setdefault(name, set()).add(tables[edge["from"]])
    return dict(sorted(found.items()))


def table_owners(here, declaration):
    """{table: load lane} of the tables the loads in `here` write (the declaration's write grants: one writer each)."""
    return {table: job_id for job_id, grants in declaration["lanes"].items()
            if job_id in here and started_by_inputs(here[job_id]) for table in grants.get("write", [])}


def input_tables(job_id, lane, declaration, job_list=None):
    """The tables lane `job_id` reads as inputs: its select grants but those read only at a pinned snapshot (contract
    `pinned_reads`, W135) with their current tables, and those only a check reads (check_reads). A current table
    is an input of its own, versioned apart from its table (its first build appends nothing to the table)."""
    artifact = _read_json(LAKEHOUSE_CONTRACTS / "industrial_complex_lakehouse_contracts.json")["contracts"]
    pinned = set(lane.get("pinned_reads", {}))
    skipped = {*pinned, *check_reads(job_id, job_list, declaration)}
    skipped |= {artifact[t]["current_table"] for t in skipped if artifact.get(t, {}).get("current_table")}
    return sorted(set(declaration["lanes"].get(job_id, {}).get("select", [])) - skipped)


# The relation of an edge a check reads along: the contract step's region rule reads the 법정동 code tables to judge
# the table the edge ends at.
VALIDATES = "validates"


def pipeline_graph():
    """The pipeline graph (GRAPH), read once per path."""
    return _read_json(GRAPH)


@functools.cache
def _read_json(path):
    return json.loads(path.read_text(encoding="utf-8"))


def check_reads(job_id, job_list=None, declaration=None):
    """The tables lane `job_id`'s job reads only along a running `validates` edge (carried_edges), or, for a load (a
    write grant), only in its contract step (the 법정동 code tables, declared_definitions CHECK_READS): a
    check's read.
    The grant lets the check read it, but its change is not the lane's input: the check judges it again at the lane's
    next run (coordinator 2026-12-10, W134: the boundary load's region rule reads the code tables the pairing writes,
    and the pairing reads the boundaries, so as an input it would be a cycle of lanes)."""
    by_id = {entry["id"]: entry for entry in all_jobs(job_list)}
    if job_id not in by_id:
        return set()
    graph = pipeline_graph()
    edges = {edge["id"]: edge for edge in graph["edges"]}
    tables = {node["id"]: node["table_name"] for node in graph["nodes"] if node.get("table_name")}
    carried = carried_edges(by_id[job_id], edges)
    checked = {tables[edge["from"]] for edge in carried if edge["relation"] == VALIDATES and edge["from"] in tables}
    if (declaration or lakekeeper_declaration())["lanes"].get(job_id, {}).get("write"):
        from foundation_dagster import contract_judge

        checked |= {contract_judge.CODE_CHANGE_TABLE, contract_judge.CODE_SNAPSHOT_TABLE}
    read = {tables[edge["from"]] for edge in carried if edge["relation"] != VALIDATES and edge["from"] in tables}
    return checked - read


def load_cycle(platform=None, job_list=None, declaration=None):
    """A cycle of lanes here, each a producer of the next (producers), as [a, b, ..., a]; None without one. Dagster
    refuses a cycle among the lanes' ops (their asset job), so a real one is a contract error: one side reads the
    other's table at a pinned snapshot and says so in its `pinned_reads`."""
    platform = platform or contract()
    job_list = job_list or jobs()
    declaration = declaration or lakekeeper_declaration()
    here = lanes_here(platform)
    ids = {entry["id"] for entry in all_jobs(job_list)}
    after = {job_id: producers(job_id, platform, job_list, declaration)
             for job_id, lane in here.items() if started_by_inputs(lane) and job_id in ids}
    state, trail = {}, []

    def visit(job_id):
        state[job_id] = "open"
        trail.append(job_id)
        for producer in after.get(job_id, []):
            if state.get(producer) == "open":
                return [*trail[trail.index(producer):], producer][::-1]
            if producer not in state and (found := visit(producer)):
                return found
        trail.pop()
        state[job_id] = "done"
        return None

    for job_id in sorted(after):
        if job_id not in state and (found := visit(job_id)):
            return found
    return None


def contract_value(reference):
    """The value `<file>#<JSON pointer>` names; `@<path>` is under the platform root, else contracts/lakehouse."""
    name, _, pointer = reference.partition("#")
    path = PLATFORM_ROOT / name[1:] if name.startswith("@") else LAKEHOUSE_CONTRACTS / name
    return resolve(json.loads(path.read_text(encoding="utf-8")), pointer)


def cron_of(declared):
    """(cron, timezone) of a schedule declaration (schedule.py), placed when the contract was read."""
    return declared["cron"], declared["timezone"]


def beat(lane):
    return cron_of(lane["beat"])


def freshness_days(lane):
    """The days within which a collector's run must have read its source to the end, from the pointer into its source
    contract (`freshness`); None for a lane that states none."""
    if "freshness" not in lane:
        return None
    days = contract_value(lane["freshness"])
    if isinstance(days, bool) or not isinstance(days, int) or days < 1:
        raise ValueError(f"{lane['freshness']} is not a whole number of days")
    return days


def unfetched_within_hours(lane):
    """The hours within which a listed file must be in Bronze (`files.unfetched_within_hours`); None
    for a lane that states none."""
    return lane.get("files", {}).get("unfetched_within_hours")


def unfetched_late(summary, hours, now, fetching=frozenset(), task_prefix=""):
    """Per source of a plan's `unfetched` (per source: the files Bronze lacks of what it lists, each with its release,
    provider date and bytes), the files no run is fetching whose provider date is older than `hours` at `now`, an
    undated one counting as the oldest: how many, their bytes and the oldest date. A file whose
    partition is in `fetching` (a RAON archive's is `task_prefix` and its release) is a run's, whose failure alarms;
    it counts again at the next plan when that run failed (W123m). None when the plan reported no `unfetched`: what it
    cannot see is late."""
    unfetched = (summary or {}).get("unfetched")
    if not isinstance(unfetched, dict):
        return None
    bound = now - datetime.timedelta(hours=hours)
    late = {}
    for source, entry in sorted(unfetched.items()):
        files = [file for file in entry["lacking"]
                 if (task_prefix if file["task"] else "") + file["release"] not in fetching
                 and (file["listed"] is None or datetime.datetime.fromisoformat(file["listed"]).replace(
                     tzinfo=datetime.timezone.utc) < bound)]
        if files:
            dates = [file["listed"] for file in files]
            late[source] = {"files": len(files), "bytes": sum(file["bytes"] for file in files),
                            "oldest_listed": None if None in dates else min(dates)}
    return late


def vendor_function(platform):
    return f"{platform['tags']['project']}-r2-vend"


def lane_role_name(platform, lane):
    """The lane's run role name, infra/aws/collect.tf's name with local.lane_role_suffix: IAM caps it at 64, so a longer one keeps
    its first 55 characters and ends in its own sha256's first 8 (the CDK's unique-name rule; incident: B2 plan)."""
    name = f"{platform['tags']['project']}-{lane['role']}"
    return name if len(name) <= 64 else f"{name[:55]}-{hashlib.sha256(name.encode()).hexdigest()[:8]}"


def run_role_arn(platform, name):
    """The run role `name`, under the contract's run path, the only one Dagster may pass (infra/aws)."""
    return f"arn:aws:iam::{platform['account']['id']}:role{platform['ecs']['run_role_path']}{name}"


def lane_role_arn(platform, lane):
    """The lane's run role."""
    return run_role_arn(platform, lane_role_name(platform, lane))


def task_tags(platform, size, kind, role=None):
    """The ECS task of a run (dagster-aws's EcsRunLauncher reads these tags): its size class, by name, or a size of its
    own, its kind, and its role `<project>-<role>`, the default run role when it names none."""
    size = platform["collect"]["size_classes"][size] if isinstance(size, str) else size
    tags = {"ecs/cpu": str(size["cpu"]), "ecs/memory": str(size["memory"]), KIND_TAG: kind}
    if "ephemeral_storage_gib" in size:
        # The task's own disk beyond Fargate's 20 GiB default.
        tags["ecs/ephemeral_storage"] = str(size["ephemeral_storage_gib"])
    if role:
        arn = run_role_arn(platform, f"{platform['tags']['project']}-{role}")
        tags["ecs/task_overrides"] = json.dumps({"taskRoleArn": arn})
    return tags


def on_run_capacity(platform, kwargs, provider=None):
    """RunTask's `kwargs` on the capacity of the run that starts the task: its capacity provider when the run knows it
    (a file run of a task lane is on demand, contract ecs.long_run_capacity_reason), else the runs' strategy (contract
    ecs.run_capacity_provider_strategy, W128), in place of the launch type they name: RunTask takes one or the other."""
    placed = {name: value for name, value in kwargs.items() if name not in ("launchType", "capacityProviderStrategy")}
    strategy = [{"capacityProvider": provider, "weight": 1}] if provider else platform["ecs"]["run_capacity_provider_strategy"]
    return {**placed, "capacityProviderStrategy": strategy}


def child_task_kwargs(platform, ecs, ec2):
    """Where a task that a run starts (task_lane.py, maintenance.py) runs: the run's own cluster and network, as
    dagster-aws's run launcher finds them (0.29.27 ecs/tasks.py get_task_kwargs_from_current_task, which copies the
    run task's launch type), on the run's own capacity provider (on_run_capacity)."""
    from dagster_aws.ecs.tasks import (get_current_ecs_task, get_current_ecs_task_metadata,
                                       get_task_kwargs_from_current_task)

    current = get_current_ecs_task_metadata()
    task = get_current_ecs_task(ecs, current.task_arn, current.cluster)
    return on_run_capacity(platform, get_task_kwargs_from_current_task(ec2, current.cluster, task), task.get("capacityProviderName"))


def kind(job_id, lane, job_list=None):
    """The run's kind, its assets' group: its job's dagster_group (collect, silver). The run queue does not limit by
    kind."""
    return job(job_id, job_list)["dagster_group"]


# dagster-aws's per-run RunTask kwargs, laid over the launcher's own (0.29.27 ecs/launcher.py run_task_kwargs.update).
RUN_TASK_KWARGS_TAG = "ecs/run_task_kwargs"
# A job whose run commits as it goes (jobs/platform.definition.json commits_means): a run cut midway loses at
# most the unit in progress, so its load runs on Spot (run_tags; orchestration/tests/test_aws_run_capacity.py shows it).
AS_IT_GOES = "as_it_goes"
# The command whose builds write a table's rows by 시도 (kind_versions_build.rs).
VERSIONS_COMMAND = "run-gold-versions"
# Dagster's tags of the partitions one run builds, the first and the last in their order (dagster._core.storage.tags
# ASSET_PARTITION_RANGE_START_TAG and _END_TAG; this module imports no dagster).
PARTITION_RANGE_TAGS = ("dagster/asset_partition_range_start", "dagster/asset_partition_range_end")


def cut_into_sido(job_id, lane, job_list=None):
    """Whether lane `job_id`'s assets are partitioned by 시도 (sido_partitions.py): the tables of a versions build, or the
    sections of a document, whose job commits as it goes."""
    return ((lane["command"] == VERSIONS_COMMAND or "sections" in lane)
            and job(job_id, job_list).get("commits") == AS_IT_GOES)


def every_sido(platform):
    """The tags of a run of every 시도 partition (contract collect.sido_partitions), from the first to the last."""
    codes = platform["collect"]["sido_partitions"]["codes"]
    return dict(zip(PARTITION_RANGE_TAGS, (codes[0], codes[-1]), strict=True))


def in_one_run(platform, lanes, job_list=None):
    """{lane: the tags of its run of every 시도 (every_sido)} of each of `lanes` cut into 시도 that builds them all in one
    run, for whoever asks for them all (approved_rebuilds.py, operator_requests.py, prod_check.py): its command reads the
    nation once and commits each 시도 after it, where a run a 시도 reads the nation again each time (2026-12-28: minutes of
    reading for seconds of building). A lane that keeps what it read for its next run (a place under the work store's
    expiring prefix: the real transactions, whose every 시도 is long) runs once a 시도."""
    kept = platform["collect"]["work_store"]["expiring_prefix"]
    return {job_id: every_sido(platform) for job_id, lane in lanes.items()
            if cut_into_sido(job_id, lane, job_list)
            and not any(prefix.startswith(kept) for prefix in lane["write_prefixes"])}
# Dagster's run priority (QueuedRunCoordinator: the higher dequeues first; default 0).
PRIORITY_TAG = "dagster/priority"
# What makes a source key a login: its slot holds an account's name and password (collect.source_secret_fields).
LOGIN_FIELDS = {"username", "password"}


def is_login(platform, key):
    """Whether source key `key` is a login (LOGIN_FIELDS among its slot's fields): a session the provider gives one
    holder at a time."""
    return LOGIN_FIELDS <= set(platform["collect"].get("source_secret_fields", {}).get(key, {}))


def pool(job_id, lane, platform=None):
    """The lane's Dagster pool. Each pool has one slot (dagster.yaml `concurrency.pools.default_limit`), so one run of
    a lane at a time, however it was started. A lane that signs in with a login (is_login: the V-World account) is in
    that login's pool, as the provider keeps one session of an account; one that names its provider `site`, in that
    site's, so a site's lanes take turns whenever their days put them. A key that is no login (data.go.kr's service
    key) pools nothing: the provider limits each API on its own, a run paces each it asks, and no two lanes share one."""
    keys = lane.get("secrets", [])
    if len(keys) > 1:
        raise ValueError(f"{job_id} asks with {len(keys)} provider keys; a run is in one pool")
    login = keys and is_login(platform or contract(), keys[0])
    return f"key/{keys[0]}" if login else f"site/{lane['site']}" if "site" in lane else job_id


def run_tags(platform, job_id, lane, job_list=None):
    """The run's ECS task: the lane's role and size class, and its kind and lane labels. The lane's sensor and its job
    carry them (lanes.py). Its time is the platform's one ceiling, the instance's run monitoring, unless a cost holds it
    (below)."""
    tags = {
        **task_tags(platform, lane["size"], kind(job_id, lane, job_list)),
        "ecs/task_overrides": json.dumps({"taskRoleArn": lane_role_arn(platform, lane)}),
        LANE_TAG: job_id,
    }
    if started_by_inputs(lane) and job(job_id, job_list).get("commits") != AS_IT_GOES:
        # A load whose job commits once at its end cannot resume mid-way, so it runs on demand (contract
        # ecs.long_run_capacity_reason): a Spot reclaim spends a retry and repeats the whole load (2026-12-04: two
        # land loads cut about 50 minutes in). A load that commits as it goes stays on Spot as a collector does: the
        # run's retry resumes after its last commit (W136, 2026-12-11). A job that states no commits is on demand.
        tags[RUN_TASK_KWARGS_TAG] = json.dumps(
            {"capacityProviderStrategy": platform["ecs"]["long_run_capacity_provider_strategy"]})
    held = platform["checks"]["code_changed"].get("approved", {}).get(job_id) or lane.get("tiles")
    if held:
        # The owner's approved rebuild (code_change.approval), else a tile lane's own cost (tiles.max_cost_usd): each run's
        # ceiling on time, which Dagster's run monitoring holds (owner 2026-12-19: over the cost, stop and report).
        tags["dagster/max_runtime"] = str(run_seconds(platform, job_id, held["max_cost_usd"]))
    return tags


def run_seconds(platform, job_id, max_cost_usd):
    """How long a lane's run may run for `max_cost_usd`: the cost over its hourly price (hourly_usd)."""
    return int(max_cost_usd / hourly_usd(platform, job_id) * 3600)


def hourly_usd(platform, job_id):
    """The on-demand price of an hour of a lane's run (contract checks.code_changed): of every task it holds, its own
    (run_tags) and the one it starts and waits for (task_of), and of the databases it restores (restored_database.py). A
    job that is no lane (checks.launch.jobs) names its block there."""
    block = platform["checks"]["launch"]["jobs"].get(job_id, {}).get("block", "").split(".")
    lane = platform["collect"]["lanes"].get(job_id) or functools.reduce(operator.getitem, block, platform)
    tasks = [platform["collect"]["size_classes"][lane["size"]], *filter(None, [task_of(lane)])]
    return (sum(run_usage.hourly_usd(task, platform["checks"]["code_changed"]) for task in tasks)
            + sum(each["hourly_usd"] for each in lane.get("restored_databases", {}).values()))


def files_run_tags(platform, job_id, lane, job_list=None):
    """The tags of a run of the lane's file partitions: the lane's, one priority below its own runs: a plan of its pool
    that waits goes before the next file, so a backlog of files (the V-World sweep's RAON archives, one run per file)
    delays a daily plan by one file at most (W123n). A failed file's step is retried by the lanes' one step retry
    (`step_retry`), which skips the files Bronze holds."""
    tags = {**run_tags(platform, job_id, lane, job_list), PRIORITY_TAG: "-1"}
    if lane["files"].get("task"):
        # A file run that waits on its own long task runs on demand, and its task with it (contract
        # ecs.long_run_capacity_reason): a Spot reclaim would cut the task under it.
        tags[RUN_TASK_KWARGS_TAG] = json.dumps({"capacityProviderStrategy": platform["ecs"]["long_run_capacity_provider_strategy"]})
    return tags


def step_failure(context, job_id, step, error, load, metadata=None):
    """The Failure a lane's step raises for `error` (NotReady, RunFailed): every step's one route into Dagster's
    RetryPolicy (W145). A failed run is retried in the run only as retried_in_run classifies it (`load`: a load's step);
    a lane that is not ready is not. `metadata`: what the Failure carries (a run's memory facts, memory_facts)."""
    from dagster import Failure

    report = getattr(error, "report", None)
    tell_blocked(context, report)
    if isinstance(error, RunFailed) and retried_in_run(load, report):
        return Failure(f"{job_id} {step}: {error}", allow_retries=True, metadata=metadata)
    return deterministic_failure(context, f"{job_id} {step}: {error}", metadata, report)


def state_prefix(platform, job_id):
    return f"{platform['collect']['state_prefix']}{job_id}/"


class Report(typing.NamedTuple):
    """What a launched command reported (lanes.py reads it from its Dagster Pipes messages): its outcome word
    (None when it reported none), what it waits for (None when it is ready), how it failed (None when it exited 0),
    and the launcher's own record of the run, which this module only hands back."""
    outcome: str | None = None
    waiting: str | None = None
    failed: str | None = None
    record: object = None
    # The summary the command reported with its outcome (foundation_publisher_core::pipes::outcome), None without one.
    summary: object = None
    # How the command exited when it failed: its exit code, negative for the signal that ended it; None when it exited
    # 0 or did not run (retried_in_run).
    code: int | None = None
    # What the command used of its task (run_usage.measured): its peak resident memory in KiB, its CPU seconds, the most
    # the task's disk held and that disk's size; None when it did not run.
    peak_rss_kib: int | None = None
    cpu_seconds: float | None = None
    peak_disk_mib: int | None = None
    disk_mib: int | None = None
    # The memory in MiB of the ECS task the command ran in when that is the lane's own (`task`, task_lane.py); None for
    # the run's own task, whose memory is the lane's size class.
    memory_mib: int | None = None


# A run whose command's peak reaches this share of its task's memory is near its limit (80%).
NEAR_LIMIT_SHARE = 0.8


def memory_facts(platform, lane, report, warn=None, job_id=None):
    """What the run used beside what its task has: the command's peak resident memory and the memory of
    the task it ran in (`report.memory_mib`, else the lane's size class), in MiB, and whether the peak is near that
    limit. Every AWS run records them, so a lane's size is read from its runs (Dagster's metadata plots per asset)
    rather than set by hand, and a lane near its limit is named (`warn`, a run's log) before it fails. Empty when the
    command did not run."""
    if report is None or report.peak_rss_kib is None:
        return {}
    memory = report.memory_mib or platform["collect"]["size_classes"][lane["size"]]["memory"]
    peak = report.peak_rss_kib // 1024
    near = peak >= NEAR_LIMIT_SHARE * memory
    if near and warn is not None:
        warn(f"{job_id}: its command peaked at {peak} MiB of its task's {memory} MiB, near its limit: "
             "its size is set from its runs' peak_rss_mib")
    # Its CPU seconds over its wall seconds are the vCPUs it used: a smaller size saves nothing on a run that used them all.
    return {"peak_rss_mib": peak, "task_memory_mib": memory, "near_memory_limit": near, "cpu_seconds": report.cpu_seconds,
            "peak_disk_mib": report.peak_disk_mib, "task_disk_mib": report.disk_mib}


class RunFailed(Exception):
    """The vendor refused, or the command failed or reported a word no lane takes; the message holds no value. It
    carries the command's report when the command ran."""

    def __init__(self, message, report=None):
        super().__init__(message)
        self.report = report


class NotReady(Exception):
    """The lane asked its source nothing: what it waits for (a slot's name or the state), never a value. It carries
    the command's report when the command ran and said so (`ran`: lanes.py then materializes at the unchanged
    data version); before its command a lane asked nothing at all."""

    def __init__(self, what, report=None):
        super().__init__(what)
        self.report = report

    @property
    def ran(self):
        return self.report is not None


def vended(client, function, job_id, run_id):
    """The vendor's credentials for lane `job_id`, through the lane's alias."""
    response = client.invoke(FunctionName=f"{function}:{job_id}", InvocationType="RequestResponse",
                             Payload=json.dumps({"call": "credentials", "lane": job_id, "run_id": run_id}).encode())
    answer = json.loads(response["Payload"].read() or b"{}")
    if response.get("FunctionError"):
        raise RunFailed(f"the vendor failed for {job_id} ({response['FunctionError']}: {answer.get('errorType', '')})")
    if "refused" in answer:
        raise RunFailed(f"the vendor refused {job_id}: {answer['refused']}")
    if "inert" in answer:
        raise NotReady(f"the vendor's secret {answer['inert']} has no value yet")
    return answer


def credential_process(job_id, run_id, role="writer"):
    """The command that prints lane `job_id`'s fresh `role` keys (writer or reader), as the SDK's credential_process
    reads them."""
    if role not in CREDENTIAL_ROLES:
        raise ValueError(f"a credential role is one of {CREDENTIAL_ROLES}, not {role!r}")
    return shlex.join([sys.executable, str(pathlib.Path(__file__).resolve()), CREDENTIAL_PROCESS, job_id, run_id, role])


def credential_process_answer(credentials, role="writer"):
    """The vendor's `role` keys in credential_process's JSON (Version 1, with the time they expire)."""
    pair = credentials["tile_derivatives"][TILE_ROLES[role]] if role in TILE_ROLES else credentials[role]
    return {"Version": 1, "AccessKeyId": pair["access_key_id"], "SecretAccessKey": pair["secret_access_key"],
            "SessionToken": pair["session_token"], "Expiration": pair["expiration"]}


def source_slot(platform, name):
    """The secret that holds the source key `name` (infra/aws collect.tf makes it)."""
    return f"{platform['tags']['project']}/source/{platform['collect']['source_secrets'][name]}"


def source_keys(client, platform, lane):
    """{env name: value} of the lane's source keys; NotReady names a slot that has no value yet, or a field of a
    slot of several values (collect.source_secret_fields) that it lacks. No message holds a value."""
    fields = platform["collect"].get("source_secret_fields", {})
    found = {}
    for name in lane["secrets"]:
        slot = source_slot(platform, name)
        try:
            value = client.get_secret_value(SecretId=slot)["SecretString"].strip()
        except client.exceptions.ResourceNotFoundException:
            value = ""
        if not value:
            raise NotReady(f"the source key slot {slot} has no value yet")
        if name not in fields:
            found[name] = value
            continue
        try:
            values = json.loads(base64.b64decode(value, validate=True).decode("utf-8"))
        except (binascii.Error, UnicodeDecodeError, ValueError):
            values = None
        if not isinstance(values, dict):
            raise NotReady(f"the source key slot {slot} does not hold base64 of a JSON object")
        for field, env_name in fields[name].items():
            if not isinstance(values.get(field), str) or not values[field].strip():
                raise NotReady(f"the source key slot {slot} has no {field}")
            found[env_name] = values[field]
    return found


def lakekeeper_declaration():
    """The generated declaration of the Lakekeeper catalog: its tables and each lane's grants."""
    return json.loads(LAKEKEEPER.read_text(encoding="utf-8"))


# A principal's client fields, and the catalog's address, the same for every principal (infra/aws-lakekeeper/parameters.tf
# writes them all as SSM parameters).
PRINCIPAL_FIELDS = ("client_id", "client_secret")
CATALOG_FIELDS = ("token_uri", "scope", "catalog_uri", "warehouse")


def client_parameters(catalog_name, principal):
    """{field: SSM parameter name} of `principal`'s catalog client, as infra/aws-lakekeeper/parameters.tf names them."""
    return {**{field: f"/{catalog_name}/principal/{principal}/{field}" for field in PRINCIPAL_FIELDS},
            **{field: f"/{catalog_name}/catalog/{field}" for field in CATALOG_FIELDS}}


def glue_client(platform):
    """{env name: value} of a run whose tables are at AWS Glue's catalog, where its task's role is all it is known by."""
    return {env_name("LAKEHOUSE_CATALOG_PROVIDER"): "aws_glue",
            env_name("LAKEHOUSE_CATALOG_URI"): f"https://glue.{platform['region']}.amazonaws.com/iceberg",
            env_name("LAKEHOUSE_WAREHOUSE"): platform["account"]["id"]}


def metadata_at(s3, location):
    """A table's metadata as the file at `location` holds it, which is where AWS Glue's entry of it points."""
    bucket, _, key = location.removeprefix("s3://").partition("/")
    held = s3.get_object(Bucket=bucket, Key=key)["Body"].read()
    return json.loads(gzip.decompress(held) if held.startswith(b"\x1f\x8b") else held)


def catalog_client(parameters, job_id, declaration=None, catalog=None):
    """{env name: value} of the lane's client of the catalog the tables are at (contract lakehouse.catalog), or {} for a
    lane that holds no grant. The Lakekeeper client is read by `parameters` (an SSM client) in one GetParameters: the
    publisher is then in Lakekeeper mode (lakehouse_catalog::CatalogSettings), and NotReady names the fields that are not
    there yet (an apply that has not written them). `job_id` may be the checks' reader principal (contract
    checks.catalog_principal), which selects every declared table."""
    platform = contract()
    declaration = declaration or lakekeeper_declaration()
    if job_id not in declaration["lanes"] and job_id != platform["checks"]["catalog_principal"]:
        return {}
    if platform["lakehouse"]["catalog"] == "glue":
        return glue_client(platform)
    catalog = catalog or json.loads(LAKEKEEPER_CONTRACT.read_text(encoding="utf-8"))
    names = client_parameters(catalog["name"], job_id)
    answer = parameters.get_parameters(Names=list(names.values()), WithDecryption=True)
    found = {parameter["Name"]: parameter["Value"] for parameter in answer["Parameters"]}
    held = {field: found.get(name, "").strip() for field, name in names.items()}
    missing = [field for field, value in held.items() if not value]
    if missing:
        raise NotReady(f"the catalog client of {job_id} lacks {missing} under /{catalog['name']}/ (applied by "
                       "infra/aws-lakekeeper)")
    return {
        env_name("LAKEHOUSE_CATALOG_PROVIDER"): "iceberg_rest",
        env_name("LAKEHOUSE_CATALOG_URI"): held["catalog_uri"],
        env_name("LAKEHOUSE_WAREHOUSE"): held["warehouse"],
        env_name("LAKEHOUSE_CATALOG_CLIENT_ID"): held["client_id"],
        env_name("LAKEHOUSE_CATALOG_CLIENT_SECRET"): held["client_secret"],
        env_name("LAKEHOUSE_CATALOG_CLIENT_TOKEN_URI"): held["token_uri"],
        env_name("LAKEHOUSE_CATALOG_CLIENT_SCOPE"): held["scope"],
    }


# The run's one token of each catalog client, handed to every command the run starts (catalog_tokens.py).
RUN_TOKENS = catalog_tokens.RunTokens()


def run_catalog_client(parameters, job_id):
    """catalog_client of lane `job_id` with the run's token of it (catalog_tokens.RunTokens), in the variable the
    publisher starts its token store from: what every command a run starts takes, so none asks Cognito for its own."""
    client = catalog_client(parameters, job_id)
    handed = RUN_TOKENS.handed(*(client.get(env_name(f"LAKEHOUSE_CATALOG_CLIENT_{field}"), "")
                                 for field in ("TOKEN_URI", "ID", "SECRET", "SCOPE")))
    return {**client, **({env_name("LAKEHOUSE_CATALOG_HANDED_TOKENS"): handed} if handed else {})}


def database_url(client, platform, role="runtime"):
    """The foundation database as `role`, over TLS: the one way a run connects. The contract names each role's secret
    (database.foundation.<role>_secret); the two erasure roles share one, each with its own keys. A role it does not name
    is a KeyError."""
    foundation = platform["database"]["foundation"]
    shared = role in ("member_erase", "listing_eraser")
    secret = json.loads(client.get_secret_value(SecretId=foundation["erasure_secret" if shared else f"{role}_secret"])["SecretString"])
    username, password = (secret[f"{role}_{key}" if shared else key] for key in ("username", "password"))
    return "postgres://{}:{}@{}:{}/{}?sslmode=verify-full".format(
        urllib.parse.quote(username, safe=""), urllib.parse.quote(password, safe=""),
        secret["host"], secret["port"], secret["dbname"])


def endpoint(credentials):
    return f"https://{credentials['account_id']}.r2.cloudflarestorage.com"


def object_store(credentials):
    """An S3 client on the lakehouse bucket with the lane's writer credentials (its prefixes only)."""
    import boto3
    from botocore.config import Config

    writer = credentials["writer"]
    return boto3.client("s3", endpoint_url=endpoint(credentials), region_name="auto",
                        aws_access_key_id=writer["access_key_id"], aws_secret_access_key=writer["secret_access_key"],
                        aws_session_token=writer["session_token"],
                        config=Config(signature_version="s3v4", retries={"max_attempts": 5, "mode": "standard"}))


def newest(store, bucket, prefix):
    """The key of the newest object under `prefix` (keys start with a UTC time), or None."""
    keys = []
    for page in store.get_paginator("list_objects_v2").paginate(Bucket=bucket, Prefix=prefix):
        keys.extend(item["Key"] for item in page.get("Contents", []))
    return max(keys) if keys else None


def unpack(blob, into):
    """Unpacks a state tarball into `into`, refusing any member that would land outside it."""
    into = pathlib.Path(into)
    with tarfile.open(fileobj=io.BytesIO(blob), mode="r:gz") as archive:
        archive.extractall(into, filter="data")


def pack(directory):
    """The directory as a gzipped tarball, its members in name order so the same state packs the same."""
    directory = pathlib.Path(directory)
    buffer = io.BytesIO()
    with tarfile.open(fileobj=buffer, mode="w:gz") as archive:
        for path in sorted(directory.rglob("*")):
            if path.is_file():
                info = archive.gettarinfo(str(path), arcname=str(path.relative_to(directory)))
                info.mtime, info.uid, info.gid, info.uname, info.gname = 0, 0, 0, "", ""
                with path.open("rb") as handle:
                    archive.addfile(info, handle)
    return buffer.getvalue()


def digest(directory):
    """A digest of the directory's files and bytes, to write a new state object only when the state changed."""
    directory = pathlib.Path(directory)
    hasher = hashlib.sha256()
    for path in sorted(directory.rglob("*")):
        if path.is_file():
            hasher.update(str(path.relative_to(directory)).encode())
            hasher.update(path.read_bytes())
    return hasher.hexdigest()


def restore(store, bucket, prefix, into, handover=OVERLAP):
    """Loads the lane's newest state into `into`: (key read, "aws" | "host"). NotReady with no state at all."""
    for side in ("aws", "host"):
        key = newest(store, bucket, f"{prefix}{side}/")
        if key:
            unpack(store.get_object(Bucket=bucket, Key=key)["Body"].read(), into)
            return key, side
    if handover == NONE:
        # No host copy to wait for: a new source starts from nothing, and its whole history is what it asks.
        return None, "empty"
    raise NotReady(f"no state under {prefix} yet: the host copy writes one after its next run")


def save(store, bucket, prefix, run_id, directory, now=None):
    """Writes the state as a new object `<prefix>aws/<UTC time>-<run id>.tar.gz`; returns its key."""
    stamp = (now or datetime.datetime.now(datetime.timezone.utc)).strftime("%Y%m%dT%H%M%SZ")
    key = f"{prefix}aws/{stamp}-{run_id}.tar.gz"
    store.put_object(Bucket=bucket, Key=key, Body=pack(directory), ContentType="application/gzip", IfNoneMatch="*")
    return key


# The 시도 an attended run verifies (two digits), and the commands whose runs do it (served_matches_gold, findings.py).
VERIFY_SIDO_TAG = "perfectory-platform/verify-sido"
VERIFYING_COMMANDS = ("export-industrial-complex-gold-profiles",)
COUNT_ONLY_TAG = "perfectory-platform/count-only"  # a board's owed posts counted and none read (prod-check launch-run)
# The editions older than those a Silver table holds that a person named for a run (comma-separated), which it sets under
# them (silver_refresh.rs PAST_EDITIONS_ENV). No automation puts it on a run, so no daily run spends on an older edition.
PAST_EDITIONS_TAG = "perfectory-platform/past-editions"
APPROVED_TAG = "perfectory-platform/approved-national"  # the owner's approval of a held load's run (code_change.held)


def attended_environment(lane, tags):
    """What an attended run's tags give the lane's command: the 시도 it verifies, that it only counts and the older
    editions it sets under the held ones, or nothing. The one 시도 a run narrows to is its config's
    (sido_partitions.RunScope)."""
    given = {"VERIFY_SIDO": (tags.get(VERIFY_SIDO_TAG) or "").strip(),
             "COUNT_ONLY": (tags.get(COUNT_ONLY_TAG) or "").strip(),
             "PAST_EDITIONS": (tags.get(PAST_EDITIONS_TAG) or "").strip()}
    return {f"{lane['env_prefix']}_{name}": value for name, value in given.items() if value}


# The lines a run's log keeps of the publisher's: what each DuckDB engine was given (its memory limit, read from the
# ECS task metadata endpoint on Fargate, its threads and spill ceiling), the evidence of a run killed for memory (W129),
# and how many rows a dataset folder was given empty because they name a person.
ENGINE_LOG_FILTER = ("foundation_publisher_silver::duckdb_parquet_stage=info,"
                     "foundation_publisher_silver::dataset_stage=info")


def engine_log_environment():
    """The log filter that lets those lines reach the task's log."""
    return {"RUST_LOG": ENGINE_LOG_FILTER}


def lakehouse_environment(credentials):
    """Where the lakehouse bucket is, as the vendor answers it."""
    return {env_name("R2_LAKEHOUSE_ENDPOINT"): endpoint(credentials),
            env_name("R2_LAKEHOUSE_BUCKET"): credentials["bucket"],
            env_name("R2_LAKEHOUSE_REGION"): "auto"}


def reader_environment(reader, refresh):
    """The read-only keys of a lane with read prefixes (the RTMS lane's 법정동 table, a load's Bronze), with `refresh`,
    the command that renews them before they expire (credential_process(..., "reader")); a lane without read
    prefixes gets none."""
    if not reader:
        return {}
    return {env_name("LAKEHOUSE_READER_ACCESS_KEY_ID"): reader["access_key_id"],
            env_name("LAKEHOUSE_READER_SECRET_ACCESS_KEY"): reader["secret_access_key"],
            env_name("LAKEHOUSE_READER_SESSION_TOKEN"): reader["session_token"],
            READER_CREDENTIAL_PROCESS_ENV: refresh}


def tile_environment(lane, credentials, refresh):
    """What a tile lane reaches the tile derivatives bucket with: the pairs the vendor gives it there (nothing of any other
    lane) with the commands that renew them (`refresh`: {tile role: command}), and the actor it records (contract
    collect.tile_lane_actor_id); the tile address is the step's (tile_lane.step_environment)."""
    held = credentials.get("tile_derivatives")
    if not held:
        if "tiles" in lane:
            raise RunFailed("the vendor gave the tile lane no tile derivatives pair")
        return {}
    env = {env_name("R2_TILE_DERIVATIVES_ACCOUNT_ID"): credentials["account_id"],
           env_name("R2_TILE_DERIVATIVES_ENDPOINT"): endpoint(credentials),
           env_name("R2_TILE_DERIVATIVES_BUCKET"): held["bucket"],
           env_name("R2_TILE_DERIVATIVES_REGION"): "auto",
           env_name("R2_TILE_DERIVATIVES_PREFIX"): TILE_RELEASE_ROOT,
           f"{lane['env_prefix']}_OPERATOR_STAFF_ID": contract()["collect"]["tile_lane_actor_id"]}
    for role, pair_name in TILE_ROLES.items():
        pair, name = held[pair_name], f"FOUNDATION_PLATFORM_TILE_DERIVATIVES_{pair_name.upper()}"
        env.update({f"{name}_ACCESS_KEY_ID": pair["access_key_id"], f"{name}_SECRET_ACCESS_KEY": pair["secret_access_key"],
                    f"{name}_SESSION_TOKEN": pair["session_token"], f"{name}_CREDENTIAL_PROCESS": refresh[role]})
    return env


# The map edit gateway's writer token as a lane names it (contract collect.source_secrets): a tile release that holds
# it records its fold.
MAP_EDIT_WRITE_TOKEN = env_name("MAP_EDIT_WRITE_TOKEN")


def work_environment(platform, lane):
    """The work store for a lane with a place in it (contract collect.work_store.prefixes, a tile lane's
    tiles.work_prefix): the S3 bucket in the account's Region, reached with its task role (infra/aws collect.tf)."""
    store = platform["collect"]["work_store"]
    prefixes = [*lane["write_prefixes"], *lane.get("read_prefixes", [])]
    if "tiles" not in lane and not any(prefix.startswith(tuple(store["prefixes"])) for prefix in prefixes):
        return {}
    return {env_name("WORK_BUCKET"): store["bucket"],
            env_name("WORK_REGION"): platform["region"]}


def map_edit_environment(lane):
    """The map edit gateway's address the contract gives (r2-connections map_edit_gateway: its host and path prefix), for a lane that holds a
    token the gateway mints (collect.minted_source_secrets: the tile releases' writer, the ledger lane's reader);
    nothing for any other lane."""
    minted = json.loads(CONTRACT.read_text(encoding="utf-8"))["collect"].get("minted_source_secrets", {})
    if not any(minted.get(name, {}).get("gateway") == "map_edit_gateway" for name in lane.get("secrets", [])):
        return {}
    gateway = json.loads(R2_CONNECTIONS.read_text(encoding="utf-8"))["map_edit_gateway"]
    return {env_name("MAP_EDIT_GATEWAY_BASE_URL"): f"https://{gateway['public_hostname']}{gateway['request_path']['prefix']}"}


def environment(lane, credentials, url, keys, work, refresh, reader_refresh=None):
    """The publisher's environment for one run, with the database's address unless `url` is None; `refresh` and `reader_refresh` are the credential_process commands of
    its writer and reader pairs."""
    writer = credentials["writer"]
    prefix = lane["env_prefix"]
    env = {
        env_name("RUNTIME_ENV"): "production",
        env_name("EXECUTION_CONTEXT"): "service",
        # Its last line: time, peak RSS and bytes landed, measured as the host copy measures them.
        env_name("RUN_USAGE"): "1",
        # The version a build records and compares: its asset's, never one the binary computes.
        # A lane's task (task_lane.py) runs in an image without the baked versions: its run gives it the version.
        CODE_VERSION_ENV: os.environ.get(CODE_VERSION_ENV) or code_version(lane),
        env_name("BRONZE_OBJECT_STORAGE_DRIVER"): "r2",
        **lakehouse_environment(credentials),
        env_name("LAKEHOUSE_WRITER_ACCESS_KEY_ID"): writer["access_key_id"],
        env_name("LAKEHOUSE_WRITER_SECRET_ACCESS_KEY"): writer["secret_access_key"],
        env_name("LAKEHOUSE_WRITER_SESSION_TOKEN"): writer["session_token"],
        **reader_environment(credentials.get("reader"), reader_refresh),
        CREDENTIAL_PROCESS_ENV: refresh,
        **({} if url is None else {"DATABASE_URL": url}),
        f"{prefix}_OUTPUT_DIR": str(work / "output"),
        f"{prefix}_STATE_DIR": str(work / "state"),
    }
    for name in lane["work_dirs"]:
        env[f"{prefix}_{name}"] = str(work / name.lower())
    # Files of the release the command reads, as the host's job passes their paths (the parcel edition lane's
    # endpoint catalog): absolute paths under this code location's platform root, a pointer (`file#/a`) kept for the
    # reader to resolve.
    for name, relative in lane.get("platform_files", {}).items():
        env[f"{prefix}_{name}"] = str(PLATFORM_ROOT / relative)
    # A value starting with @ points into a platform file (`@<path>#<pointer>`), so a name the contract says once is not
    # written twice; a blank one stays unset, as settings::non_blank asks (data_api.service.index_sido: every 시도).
    env.update({f"{prefix}_{name}": text for name, value in lane["environment"].items()
                if (text := str(contract_value(value)) if value.startswith("@") else value).strip()})
    env.update(keys)
    return env


def task_of(lane):
    """The ECS task a lane's work runs in, or None: its whole run's (`task`, W135: the map tile bakes, whose tools only
    the tiles image holds) or its files' (`files.task`: the RAON archives)."""
    return lane.get("task") or lane.get("files", {}).get("task")


def command(lane, program=None, files=None):
    """The argv of the lane's command, or of its files' command when `files` are given."""
    program = program or os.environ.get("FOUNDATION_PLATFORM_PUBLISHER_BIN", PUBLISHER)
    name = lane["command"] if files is None else lane["files"]["command"]
    return [*program, name] if isinstance(program, (list, tuple)) else [program, name]


def collect(job_id, run_id, secrets_client, parameters_client, lambda_client, log, launch, program=None,
            store_factory=object_store, files=None):
    """One run of lane `job_id`: {"outcome", "state_read", "state_written", "seconds", "report"}. With `files` (the
    provider releases of the run's partitions), the run of the lane's files command (`files.command`) for them.

    `launch(argv, env)` runs the command and returns its Report (lanes.py: through Dagster Pipes). A command
    that reported no outcome counts as `changed`. NotReady when it asked nothing; one that wrote and waits for more
    ends as what it wrote, the ready check it failed standing in its report, so the waiting tick asks again.
    RunFailed when the vendor refused or the command failed (after its state was saved); both carry the command's
    report when it ran."""
    platform = contract()
    lane = platform["collect"]["lanes"][job_id]
    credentials = vended(lambda_client, vendor_function(platform), job_id, run_id)
    keys = {**source_keys(secrets_client, platform, lane), **run_catalog_client(parameters_client, job_id)}
    url = database_url(secrets_client, platform, lane.get("database", "runtime")) if lane["opens_database"] else None
    store, bucket, prefix = store_factory(credentials), credentials["bucket"], state_prefix(platform, job_id)
    keeps_state = lane.get("state") not in NO_STATE_OBJECT
    with tempfile.TemporaryDirectory(prefix=f"{job_id}-") as scratch:
        work = pathlib.Path(scratch)
        for name in ("output", "state", *(name.lower() for name in lane["work_dirs"])):
            (work / name).mkdir()
        if keeps_state:
            read_key, side = restore(store, bucket, prefix, work / "state", lane["handover"])
            log(f"{job_id}: state from {read_key} ({side})")
        else:
            # Its state is its table in the catalog (granted select) or the ledger and its own objects: nothing to
            # restore or save.
            read_key, side = None, lane["state"]
        before = digest(work / "state")
        started = datetime.datetime.now(datetime.timezone.utc)
        try:
            env = {**environment(lane, credentials, url, keys, work, credential_process(job_id, run_id),
                                 credential_process(job_id, run_id, "reader")),
                   **tile_environment(lane, credentials,
                                      {role: credential_process(job_id, run_id, role) for role in TILE_ROLES}),
                   **map_edit_environment(lane),
                   **work_environment(platform, lane),
                   **disk_environment(job_id),
                   ALLOWED_TABLES_ENV: tables_setting(job_id),
                   REBUILD_BRANCHES_ENV: rebuild_setting(job_id)}
            env.update(credential_profiles.environment(work, env.get(READER_CREDENTIAL_PROCESS_ENV), READER_PROFILE_ENV))
            if files is not None:
                env[f"{lane['env_prefix']}_FILE_IDS"] = ",".join(files)
            # What the command used is read here, beside the one launch every launcher is called from, so no launcher
            # measures it or can leave it out.
            with run_usage.measured(work) as used:
                report = launch(command(lane, program, files), unblank(env))
            report = report._replace(**used)
        finally:
            written = None
            if keeps_state and (digest(work / "state") != before or side == "host"):
                # Fresh keys: the run may have outlived the ones it started with.
                fresh = store_factory(vended(lambda_client, vendor_function(platform), job_id, run_id))
                written = save(fresh, bucket, prefix, run_id, work / "state")
                log(f"{job_id}: state saved as {written}")
        seconds = round((datetime.datetime.now(datetime.timezone.utc) - started).total_seconds(), 1)
    name = command(lane, ["publisher"], files)[-1]
    if report.failed:
        raise RunFailed(f"{name} failed after {seconds} s: {report.failed}", report)
    if report.waiting and report.outcome != MATERIALIZES:
        raise NotReady(report.waiting, report)
    word = report.outcome or MATERIALIZES
    if word not in (MATERIALIZES, *QUIET):
        raise RunFailed(f"{name} reported {word} after {seconds} s", report)
    return {"outcome": word, "state_read": read_key, "state_written": written, "seconds": seconds, "report": report}


def contract_checks(job_id, tables, parameters_client, latest, program=None, accounts=None, candidates=NO_TABLES,
                    accepted=None, settings=None, principal=None, beside=None):
    """[(table, check, passed, severity, metadata)] of the data contracts of `tables` (the Lakekeeper tables lane
    `job_id` writes): contract_judge's verdicts, read through the lane's catalog client by the publisher's
    `lakehouse-query`. `latest` gives each check's newest evaluation, so a table whose snapshot and rules are those of
    its last count is not counted again. `accounts(table)` gives what the run's commits of a table said became of the
    rows they read (lanes.row_accounts), which the rows check holds each table to. `candidates` (candidate_setting):
    the tables are judged where the run left them, before a reader sees them. `accepted`: the row counts the run's
    launcher accepted (accepted_rows). `settings`: the load's, as settle_candidates takes them, for a candidate's rows
    are chosen on the lane's disk as its current table will take them. `principal`: read as this catalog client, not the
    lane's, each table as readers read it (contract_check.py). `beside(read)`: what else its run asks of them
    (deals_comparison.py, and deleted with it)."""
    from foundation_dagster import contract_judge, court_sale_days

    paths = [CONTRACTS / f"{table}.odcs.yaml" for table in tables]
    client = run_catalog_client(parameters_client, principal or job_id)
    program = program or os.environ.get("FOUNDATION_PLATFORM_PUBLISHER_BIN", PUBLISHER)
    argv = [*program, "lakehouse-query"] if isinstance(program, (list, tuple)) else [program, "lakehouse-query"]
    found = []
    with tempfile.TemporaryDirectory(prefix=f"{job_id}-checks-") as work:
        # A table the lane rebuilds is judged on its branch, before it is published (settle_candidates).
        env = unblank({**os.environ, **client, env_name("LAKEHOUSE_QUERY_WORK"): work,
                       # A lane reads its graph's tables; the reader, every declared one, which `beside` asks of.
                       **({} if principal else {ALLOWED_TABLES_ENV: tables_setting(job_id)}),
                       REBUILD_BRANCHES_ENV: NO_TABLES if principal else rebuild_setting(job_id),
                       CANDIDATE_BRANCHES_ENV: candidates, **disk_environment(job_id), **(settings or {})})

        def run(lines, arguments):
            # Its stdout and stderr are its log, the step's log as they are; the answers are in the file it is given.
            # A candidate of a whole country takes as long to choose as the run may take (its time limit).
            done = subprocess.run([*argv, *arguments], input="".join(f"{line}\n" for line in lines), text=True, check=False,
                                  env=env)
            if done.returncode != 0:
                raise exited("lakehouse-query", done.returncode)

        def read(queries):
            return contract_judge.lakehouse(queries, run)

        def publish(table, check, passed, severity, metadata):
            found.append((table, check, passed, severity, metadata))

        contract_judge.check_contracts(paths, read, latest, publish)
        if region_rule_here():
            contract_judge.check_region_codes(paths, read, latest, publish)
        contract_judge.check_table_health(paths, read, latest, publish, accounts, accepted)
        if court_sale_days.SCHEDULE in tables:
            court_sale_days.check(read, publish)
        if beside:
            beside(read)
    return found


def settle_candidates(job_id, candidates, passed, parameters_client, settings=None, program=None, run=subprocess.run):
    """What becomes of the candidates a run of lane `job_id` wrote (`candidates`, candidate_setting), once its contract
    step judged them: with `passed`, the lane's rebuilds and then every candidate are their tables' `main`; otherwise the
    candidates are removed. Either way the current tables follow and the one mark that says where readers read the lane's
    tables moves to what is published (asked again, it goes on from where one was cut off), under the load's `settings`
    and its disk, for as long as the run may take: a current table's first build. The command's JSON records, one of each
    set of tables `released` or `behind` (foundation_publisher_core table_release::Settled); RunFailed when it refused."""
    if candidates == NO_TABLES:
        return []
    return branch_command([PUBLISH_CANDIDATES if passed else DISCARD_CANDIDATES], job_id, parameters_client,
                          {CANDIDATE_BRANCHES_ENV: candidates, **disk_environment(job_id), **(settings or {})}, program, run)


def exited(name, code, said=""):
    """The RunFailed of the publisher's command `name` of a contract step, which says how it exited as a lane's own does."""
    failed = f"{name} failed with code {code}{said and ': '}{said}"
    return RunFailed(failed, Report(failed=failed, code=code))


def branch_command(command, job_id, parameters_client, settings, program=None, run=subprocess.run):
    """The JSON records of the publisher's `command` (its words), run as lane `job_id`'s catalog client on its tables; its
    log is the step's."""
    program = program or os.environ.get("FOUNDATION_PLATFORM_PUBLISHER_BIN", PUBLISHER)
    argv = [*(program if isinstance(program, (list, tuple)) else [program]), *command]
    env = unblank({**os.environ, **run_catalog_client(parameters_client, job_id), ALLOWED_TABLES_ENV: tables_setting(job_id),
                   REBUILD_BRANCHES_ENV: rebuild_setting(job_id), **settings})
    done = run(argv, capture_output=True, text=True, check=False, env=env)
    if done.returncode != 0:
        raise exited(command[0], done.returncode, redact((done.stdout or "") + (done.stderr or ""))[-2000:])
    print(redact(done.stderr or ""), end="", file=sys.stderr)
    return [json.loads(line) for line in done.stdout.splitlines() if line.startswith("{")]


# The publisher commands that settle what a run wrote (lakehouse_candidate.rs).
PUBLISH_CANDIDATES, DISCARD_CANDIDATES = "lakehouse-candidate-publish", "lakehouse-candidate-discard"

# The row counts a person accepted for this one run (launch-run's `rows`), a tag of the run: {table: [the published
# version's rows, the new version's]} as JSON. The rows check of a table passes for exactly those two counts; the key and
# column checks take no such word.
ACCEPTED_ROWS_TAG = "perfectory-platform/accepted-rows"


def accepted_rows(tags):
    """{table: [rows before, rows now]} of a run's tags; {} without the tag."""
    return json.loads(tags.get(ACCEPTED_ROWS_TAG, "{}"))


def region_rule_here(declaration=None):
    """Whether the region rule runs here: the 법정동 code tables it reads are on the Lakekeeper catalog."""
    from foundation_dagster import contract_judge

    tables = set((declaration or lakekeeper_declaration())["tables"])
    return {contract_judge.CODE_SNAPSHOT_TABLE, contract_judge.CODE_CHANGE_TABLE} <= tables


if __name__ == "__main__":
    import boto3

    _platform = contract()
    # credential-process <job id> <run id> [writer|reader]: the lane's role asks the vendor through its own alias.
    if len(sys.argv) not in (4, 5) or sys.argv[1] != CREDENTIAL_PROCESS or sys.argv[4:5] not in ([], *([r] for r in CREDENTIAL_ROLES)):
        sys.exit(f"usage: {sys.argv[0]} {CREDENTIAL_PROCESS} <job id> <run id> [{'|'.join(CREDENTIAL_ROLES)}]")
    _answer = vended(boto3.client("lambda", region_name=_platform["region"]), vendor_function(_platform), sys.argv[2],
                     sys.argv[3])
    print(json.dumps(credential_process_answer(_answer, sys.argv[4] if len(sys.argv) == 5 else "writer")))
