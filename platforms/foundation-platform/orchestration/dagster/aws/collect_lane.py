"""A collector on AWS, with no host under it (root ADR-0616 A3, ADR-0623): the one engine every lane runs.

The lanes are the contract's (config/aws-platform.contract.json, collect.lanes): a job of the job list
(orchestration/jobs.v1.json, same id; the job of a lane with no host copy is AWS-only, under `aws_jobs`, with no host
unit), the publisher command it runs, its env prefix, its beat (a pointer into its
source contract), its size class, its hand-over kind and its scope. definitions.py makes one asset per lane from
this module; nothing here names a lane. For a run:

1. When: at the beat its source contract declares (ADR-0623 §1), only when no run of it is in progress. A
   handoff lane (a provider quota) runs here only while its job is off on the host in the same release
   (job_specs.runs_on_host), so the one switch that turns the host copy off turns this one on.
2. Its lakehouse access, from the credential vendor (infra/aws/r2-vend) through the lane's own alias under the
   lane's own role, with the run's id: object read-write on its write prefixes and its state prefix (and read-only
   on its read prefixes), with an expiration. Step one of ADR-0623 §2-5: a collector commits as it goes and stops
   and resumes safely, so the credentials are not renewed; a run past the lifetime loses its last request and the
   next beat goes on. Before the owner has placed the token the vendor answers inert.
3. Its source keys (contract collect.source_secrets) from Secrets Manager under its own role; its database is the
   foundation runtime role on RDS (the Bronze ledger, root ADR-0616 A1b).
4. Its state, one R2 object per run (contract collect.state_reason): the newest <state>/<lane>/aws/ object, or with
   none the newest <state>/<lane>/host/ object the host copy wrote. With neither it asks its source nothing.
5. The publisher's command, one subprocess in the run's temporary directory, launched by Dagster Pipes
   (definitions.py: PipesSubprocessClient, W119c): its output goes to the run's log stream, and it reports its
   outcome, what it waits for and its run summary as Pipes messages (foundation_publisher_core::pipes), which decide
   as the host's outcome line does (job_specs.job_outcome). Then the state goes back as a new object, also when the
   command failed or the run was stopped (the client forwards the stop to the command, which ends, before this
   module's own stop): what it asked and counted is spent either way.

A lane that is not ready (vendor inert, a source key not placed, no state to start from, its catalog client not
placed, or a command that reports itself not ready) asks nothing and says which; definitions.py turns that into a
failing readiness check (ADR-0623 §4). This module is plain Python: the launcher, Dagster's, is handed in.

A lane that states `state: ledger` keeps no state object either: what it has done is in the Bronze ledger and the
objects it wrote (the V-World parcel edition lane: the editions it accepted under the source contract's
accepted_editions.prefix), so it starts from those, never from a host state object.

A source key slot may hold several values (contract collect.source_secret_fields: the V-World login's username and
password): base64 of one JSON object, whose fields go to the environment names the contract gives them.

A lane whose job reads or writes a table of the Lakekeeper catalog (root ADR-0624; config/lakekeeper-declaration.v1.json,
generated from the pipeline graph) also gets its own catalog client: the Cognito app client of its principal, from
the SSM parameters `/<catalog>/principal/<lane>/...` whose secret its role alone may decrypt, with the catalog's
address `/<catalog>/catalog/...`, all six in one GetParameters (infra/aws-lakekeeper/parameters.tf, W128 L2). A lane that states `state: table` keeps no state object: what
it owes is that table.

A load lane's tables are held to their data contracts (root ADR-0609 §2) after each materialization: the quality
job's own evaluation (scripts/ops/data-quality-check.py, its rules read by contract_rules.py), through the lane's
catalog client and the publisher's `lakehouse-query` (contract_checks). definitions.py declares one blocking check per
rule, so a failure fails the run and reaches the alarm channel (alerts.py).

`import-ledger` is the one-off of the rollout (infra/aws/ledger-import.tf, before the service moves): the host's
exports of the ledger rows of the sources whose lanes moved (control/evidence/ledger_move/, root ADR-0616 A4) go
into the AWS ledger, each through the publisher's `import-bronze-ledger-rows`, which keeps what is there.
"""

import base64
import binascii
import datetime
import functools
import hashlib
import importlib.util
import io
import json
import os
import pathlib
import re
import shlex
import subprocess
import sys
import tarfile
import tempfile
import typing
import urllib.parse

# The shared redaction of what a subprocess printed (orchestration/dags/redact.py, W130).
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[2] / "dags"))
from redact import redact  # noqa: E402

# Each lane's Rust version (root ADR-0653), beside this file.
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import catalog_tokens  # noqa: E402
import code_versions  # noqa: E402

PLATFORM_ROOT = pathlib.Path(__file__).resolve().parents[3]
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


# The environment variable a run's command reads its lane's code version from (root ADR-0653).
CODE_VERSION_ENV = env_name("CODE_VERSION")
CONTRACT = PLATFORM_ROOT / "config" / "aws-platform.contract.json"
JOBS = PLATFORM_ROOT / "orchestration" / "jobs.v1.json"
GRAPH = PLATFORM_ROOT / "docs" / "catalog" / "pipeline-graph.v1.json"
LAKEHOUSE_CONTRACTS = PLATFORM_ROOT / "infra" / "lakehouse" / "contracts"
# What the Lakekeeper catalog holds and which lane holds which grant (generated, root ADR-0418), and the catalog's
# production contract (its name names the principal slots).
LAKEKEEPER = PLATFORM_ROOT / "config" / "lakekeeper-declaration.v1.json"
TABLE_MOVES = PLATFORM_ROOT / "config" / "table-moves.contract.json"
LAKEKEEPER_CONTRACT = PLATFORM_ROOT / "config" / "lakekeeper-prod.contract.json"
# The quality job's evaluation of the data contracts' rules, which a load lane runs after it materializes (W109f).
QUALITY = PLATFORM_ROOT / "scripts" / "ops" / "data-quality-check.py"
QUALITY_MODULE = "foundation_data_quality_check"
CONTRACTS = PLATFORM_ROOT / "contracts" / "data"
PUBLISHER = "foundation-outbox-publisher"
MATERIALIZES = "changed"
# A rule ended the run (a provider's block or refusal, or every planned API parked until its quota's reset;
# foundation_publisher_core::provider_outcome::STOPPED): the step marks its run not to be retried (definitions.py).
STOPPED = "stopped"
# An input of the run is not there yet: it asked nothing (foundation_publisher_core::pipes::not_ready).
WAITING = "waiting"
QUIET = ("unchanged", WAITING, "skipped")
# Labels of a run (the UI filters by them); the run queue limits by neither (root ADR-0630 §4).
KIND_TAG = "perfectory-platform/kind"
LANE_TAG = "perfectory-platform/lane"
HANDOFF = "handoff"
OVERLAP = "overlap"
# A source with no host copy (owner 2026-11-28, the data.go.kr RTMS lane): AWS only, from empty state at first.
NONE = "none"
# The publisher's SDK runs `<this file> credential-process <job> <run> writer` for fresh keys (AWS credential_process)
# and again before they expire: one platform time limit for every lane, however long its run (root ADR-0623 §1,
# owner 2026-11-26; W101c 2026-11-27: onbid's first AWS run took 2 h 12 min and outlived its 1 h key).
CREDENTIAL_PROCESS = "credential-process"
CREDENTIAL_PROCESS_ENV = env_name("LAKEHOUSE_WRITER_CREDENTIAL_PROCESS")
# The reader pair's command (W109g): a read-only pair is renewed as the writer is, or a run longer than its lifetime fails
# its next read (2026-12-02 00:23Z, the ILIS rebuild's fifth pass). The publisher refuses one without it
# (lakehouse_catalog::refuse_static_keys).
READER_CREDENTIAL_PROCESS_ENV = env_name("LAKEHOUSE_READER_CREDENTIAL_PROCESS")
CREDENTIAL_ROLES = ("writer", "reader", "tile_writer", "tile_reader")
# A tile lane's pairs on the tile derivatives bucket (the vendor's `tile_derivatives`, root ADR-0618 2026-12-09 addendum 5)
# and the names the publisher reads them by (tile_derivative_object_storage.rs).
TILE_ROLES = {"tile_writer": "writer", "tile_reader": "reader"}
TILE_RELEASE_ROOT = "gold/vector-tiles/releases"
R2_CONNECTIONS = PLATFORM_ROOT / "config" / "r2-connections.contract.json"
# A lane started by its inputs (a Silver or Gold load): eager() on the lanes that produce them (ADR-0623 §1-2).
INPUTS = "inputs"
# A lane whose state is its table in the catalog: no state object is restored or saved.
TABLE_STATE = "table"
# A lane whose state is the Bronze ledger and the objects it wrote: no state object either.
LEDGER_STATE = "ledger"
NO_STATE_OBJECT = (TABLE_STATE, LEDGER_STATE)
# A command that asked nothing because what it needs is not there yet (`foundation-job-not-ready <what>`).
# The rollout's one-off that moves the host's ledger exports into the AWS ledger; its vendor alias reads them.
LEDGER_IMPORT = "bronze_ledger_import"
LEDGER_EXPORTS = "control/evidence/ledger_move/"


def contract(job_list=None):
    """The platform contract, each lane's `started_by` its job's (SSOT item 5: what starts a job is said once, by its
    definition, and the lane of the same id states none)."""
    platform = json.loads(CONTRACT.read_text(encoding="utf-8"))
    started = {entry["id"]: entry.get("started_by") for entry in all_jobs(job_list)}
    for job_id, lane in platform["collect"]["lanes"].items():
        if started.get(job_id) is not None:
            lane["started_by"] = started[job_id]
    return platform


def jobs():
    return json.loads(JOBS.read_text(encoding="utf-8"))


def all_jobs(job_list=None):
    """The host's jobs and the AWS-only ones (`aws_jobs`, root ADR-0623 note 2026-12-02)."""
    job_list = job_list or jobs()
    return [*job_list["jobs"], *job_list.get("aws_jobs", [])]


def job(job_id, job_list=None):
    """The job list's entry for `job_id`, host or AWS-only."""
    return next(entry for entry in all_jobs(job_list) if entry["id"] == job_id)


# What a job's DuckDB stage holds on disk (its definition's disk_max, root ADR-0622), as the host's unit passes it
# (scripts/ci/unit_memory.py): systemd's sizes.
DISK_MAX_ENV = env_name("DUCKDB_DISK_MAX_BYTES")
DISK_SIZE = re.compile(r"([0-9]+)([KMG])")
DISK_UNITS = {"K": 1 << 10, "M": 1 << 20, "G": 1 << 30}


def disk_environment(job_id, job_list=None):
    """The disk the job declares its DuckDB stage holds, in bytes: on the task's own disk the stage spills into what is
    free past it (duckdb_parquet_stage::DISK_SHARE, root ADR-0622 2026-12-10 addendum). None when it declares none."""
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


def _dags(module):
    dags = PLATFORM_ROOT / "orchestration" / "dags"
    if str(dags) not in sys.path:
        sys.path.insert(0, str(dags))
    return importlib.import_module(module)


def _job_specs():
    return _dags("job_specs")


def on_host(job_list=None):
    """The ids of the jobs the host runs in this release (root ADR-0625's one answer)."""
    job_list = job_list or jobs()
    return _job_specs().runs_on_host(job_list, json.loads(GRAPH.read_text(encoding="utf-8")))


def lanes_here(platform=None, job_list=None):
    """{job id: lane} of the lanes that run on AWS in this release: every overlap lane, and a handoff lane only
    while its job is off on the host (contract collect.handover_reason); never a lane the contract pauses
    (`paused`, with its `paused_reason`: root ADR-0626 §8 N2 paused onbid's lane for the Bronze epoch while its
    host job stays off, so neither side writes)."""
    platform = platform or contract()
    hosted = on_host(job_list)
    return {job_id: lane for job_id, lane in platform["collect"]["lanes"].items()
            if not lane.get("paused") and (lane["handover"] in (OVERLAP, NONE) or job_id not in hosted)}


def runs_nowhere(platform=None, job_list=None, graph=None):
    """The enabled jobs neither side runs, each with why: not on the host (job_specs.runs_on_host: enabled and of a class
    its host_scope keeps) and no lane here (lanes_here). A lane the contract pauses counts only with its
    `paused_reason`. host_scope=collection took every derived job off the host around 2026-11-13..27, and the 17 that
    had no lane yet stopped with nothing failing (W121g; W134, coordinator 2026-12-10): a job the list keeps on must
    run somewhere, or be off with its `disabled_reason`. A contract test, so a PR that leaves one is refused."""
    platform = platform or contract()
    job_list = job_list or jobs()
    graph = graph if graph is not None else json.loads(GRAPH.read_text(encoding="utf-8"))
    hosted = _job_specs().runs_on_host(job_list, graph)
    lanes, here = platform["collect"]["lanes"], lanes_here(platform, job_list)
    enabled = [job["id"] for job in job_list["jobs"] if job["enabled"]] + [job["id"] for job in job_list.get("aws_jobs", [])]
    nowhere = {}
    for job_id in enabled:
        lane = lanes.get(job_id)
        if job_id in hosted or job_id in here or (lane and lane.get("paused") and str(lane.get("paused_reason", "")).strip()):
            continue
        nowhere[job_id] = ("no AWS lane" if lane is None else "paused with no paused_reason" if lane.get("paused")
                           else f"its {lane['handover']} lane waits for the host, which does not run it")
    return nowhere


def switched_off(platform=None, job_list=None):
    """{job id: its disabled_reason} of the jobs the list keeps off that no lane here runs either: what runs_nowhere
    lets pass, printed by its contract test on every run so a job switched off while its lane is pending is not
    forgotten (coordinator 2026-12-10). A job off on the host because its lane runs here is not among them. That
    each says why is job_specs' rule (load_specs: off and without a timer, disabled_reason says what turns it on)."""
    platform = platform or contract()
    job_list = job_list or jobs()
    here = lanes_here(platform, job_list)
    return {job["id"]: job.get("disabled_reason", "") for job in job_list["jobs"]
            if not job["enabled"] and job["id"] not in here}


def resolve(document, pointer):
    """The value at JSON pointer `pointer` ("/a/b") in `document`."""
    value = document
    for part in pointer.lstrip("/").split("/"):
        value = value[part.replace("~1", "/").replace("~0", "~")]
    return value


def started_by_inputs(lane):
    """Whether the lane is a load that starts on its inputs (eager), not at a beat."""
    return lane.get("started_by") == INPUTS


def code_version(lane, cut=None, rebuild=None):
    """The lane's Dagster code version (root ADR-0653): the version of the Rust its command runs (code_versions.of: its
    entry modules' code and the CODE_VERSION its shared modules declare, baked by the release image) with the digest of
    its platform_files and the modules they import (job_code_version.lane_version, root ADR-0635). A slice's (`cut`,
    one of `slices`): its contract counts without the list of slices and with the slice's own entry, so a change of one
    source's entry re-runs that slice alone. A table's asset counts its declared rebuild (`rebuild`, its id in
    rebuilds()): the apply that makes the table again, empty, gives its asset a new version, so Dagster runs the lane for
    it, which loads it from Bronze (root ADR-0124, 2026-12-10 addendum)."""
    files = sorted(lane.get("platform_files", {}).values())
    if cut is None:
        data = files_version(files)
    else:
        declared = lane["slices"]
        data = _dags("job_code_version").lane_version(files, PLATFORM_ROOT,
                                                      (declared["contract"], declared["list"], cut["entry"]))
    version = hashlib.sha256(f"{code_versions.of(lane)}\n{data or ''}".encode()).hexdigest()
    if rebuild is None:
        return version
    return hashlib.sha256(f"{version}\nrebuild {rebuild}".encode()).hexdigest()


def files_version(files):
    """The digest of `files` (platform-relative) and the modules they import (job_code_version.lane_version); None for
    none."""
    return _dags("job_code_version").lane_version(sorted(files), PLATFORM_ROOT)


@functools.cache
def rebuilds():
    """{table: id} of the declared rebuilds (config/lakekeeper-prod.contract.json reconciler.rebuild): the reconciler
    starts each on a branch of the table in the apply that declares it, `main` left as readers read it
    (lakehouse_catalog_reconcile.rs; root ADR-0124, 2026-12-15 addendum 5)."""
    return json.loads(LAKEKEEPER_CONTRACT.read_text(encoding="utf-8"))["reconciler"].get("rebuild", {})


# The declared rebuilds a lane's run writes, as `<table>=<branch>` pairs (lakehouse-infrastructure rebuild.rs
# REBUILD_BRANCHES_ENV): the run sees each branch as the table's `main` and writes it, and its contract step publishes
# it when the contract passes (publish_rebuilds).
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


def asset_code_version(lane, key, cut=None):
    """The code version of the lane's asset `key` (its path: the catalog, then the table): the lane's, its slice's
    (`cut`) and, for a table, its declared rebuild's (code_version). The asset's spec and the judgment of a re-derivation
    (derivation_environment) both take it from here, so the version a run materializes under is the one the next run
    compares with: one version of a rebuilt table, not two that differ on every run (W121g)."""
    rebuild = rebuilds().get(".".join(key.path[1:])) if key.path[0] == "iceberg" else None
    return code_version(lane, cut, rebuild)


def slices(lane):
    """The slices of a lane cut into them (contract collect.lanes.<id>.slices; coordinator 2026-12-10, root ADR-0646):
    each entry of the list `list` of the contract `contract`, by its field `name`, which reads its own table (its field
    `input`) besides the lane's shared inputs. Each slice is one asset of the lane's multi_asset: Dagster asks only for
    the slices whose own inputs or own code changed, and the command runs only those it is given
    (`<env_prefix>_SELECTED_SLICES`). Empty for a lane with none."""
    declared = lane.get("slices")
    if declared is None:
        return []
    listed = json.loads((PLATFORM_ROOT / declared["contract"]).read_text(encoding="utf-8"))[declared["list"]]
    return [{"name": entry[declared["name"]], "input": entry[declared["input"]], "entry": entry} for entry in listed]


# The run's list of tables (root ADR-0624 A1, W109g): its job's entry of the generated job-tables.v1.json (both ends of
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
    """`env`, refused when one of the platform's settings in it is blank. The publisher refuses a blank setting
    (root ADR-0410 R1, W126f), so a blank one here is this generator's error, named before the run starts."""
    blank = sorted(name for name, value in env.items() if name.startswith("FOUNDATION_") and not str(value or "").strip())
    if blank:
        raise ValueError(f"blank settings for the publisher: {blank}")
    return env


def producers(job_id, platform=None, job_list=None, declaration=None):
    """The lanes here whose runs produce an input of lane `job_id`: the collectors whose jobs' edges end at a node one
    of its edges starts from (job_specs.producers, the host's own answer for `started_by: inputs`), at a source group
    only where the Bronze slugs their edges name meet (job_specs.feeds_through), or that write a Bronze prefix it reads
    (contract `write_prefixes` and `read_prefixes`: the graph draws a source's Bronze and its Silver as one node, so a
    load and its own collector carry the same edge and the graph alone named no producer of
    legal_dong_code_snapshot_silver, nor the own collector of three more loads; W147, 2026-12-16); and the loads here
    that write a table it reads as an input (input_tables; the declaration's write grants are each table's one owner),
    so a load starts after the load it reads, not beside it (W135, coordinator 2026-12-09)."""
    platform = platform or contract()
    job_list = job_list or jobs()
    graph = json.loads(GRAPH.read_text(encoding="utf-8"))
    edges = {edge["id"]: edge for edge in graph["edges"]}
    kinds = {node["id"]: node["type"] for node in graph["nodes"]}
    by_id = {entry["id"]: entry for entry in all_jobs(job_list)}
    inputs = {edge["from"] for edge in carried_edges(by_id[job_id], edges)}
    here = lanes_here(platform, job_list)

    def feeds(other):
        shared = {edge["to"] for edge in carried_edges(by_id[other], edges)} & inputs
        return bool(shared) and _job_specs().feeds_through(by_id[other], by_id[job_id], edges, kinds, shared)

    reads = platform["collect"]["lanes"].get(job_id, {}).get("read_prefixes", [])

    def writes_what_it_reads(other):
        return any(read.startswith(write) or write.startswith(read)
                   for read in reads for write in here[other].get("write_prefixes", []))

    collectors = {other for other in here if other != job_id and other in by_id and not started_by_inputs(here[other])
                  and (feeds(other) or writes_what_it_reads(other))}
    if job_id not in here:
        return sorted(collectors)
    declaration = declaration or lakekeeper_declaration()
    owners = table_owners(here, declaration)
    loads = {owners[table] for table in input_tables(job_id, here[job_id], declaration, job_list)
             if owners.get(table, job_id) != job_id}
    return sorted(collectors | loads)


# An edge the graph has switched off (its `status`, as scripts/catalog/declared_definitions.py DISABLED): its code
# does not run, so it feeds nothing (coordinator 2026-12-10, W134).
DISABLED_EDGE = "disabled"


def carried_edges(job, edges):
    """The edges `job` carries that run: those the graph has, but not one it switched off (DISABLED_EDGE)."""
    return [edges[edge] for edge in job["pipeline_graph_edges"]
            if edge in edges and edges[edge].get("status") != DISABLED_EDGE]


def table_owners(here, declaration):
    """{table: load lane} of the tables the loads in `here` write (the declaration's write grants: one writer each)."""
    return {table: job_id for job_id, grants in declaration["lanes"].items()
            if job_id in here and started_by_inputs(here[job_id]) for table in grants.get("write", [])}


def input_tables(job_id, lane, declaration, job_list=None):
    """The tables lane `job_id` reads as inputs: its select grants but those it reads only at a pinned snapshot
    (contract `pinned_reads`: the snapshot an earlier step recorded, never the head, so the table's change is not
    its input; W135, coordinator 2026-12-09), those only a check of it reads (check_reads) and the current tables the
    contract artifact names (root ADR-0656: granted with the table they keep, whose change they are)."""
    artifact = _read_graph(LAKEHOUSE_CONTRACTS / "industrial_complex_lakehouse_contracts.json")["contracts"].values()
    skipped = {*lane.get("pinned_reads", {}), *(entry["current_table"] for entry in artifact if entry.get("current_table"))}
    return sorted(set(declaration["lanes"].get(job_id, {}).get("select", [])) - skipped - check_reads(job_id, job_list))


# The relation of an edge a check reads along: the contract step's region rule reads the 법정동 code tables to judge
# the table the edge ends at (root ADR-0609).
VALIDATES = "validates"


def pipeline_graph():
    """The pipeline graph (GRAPH), read once per path."""
    return _read_graph(GRAPH)


@functools.cache
def _read_graph(path):
    return json.loads(path.read_text(encoding="utf-8"))


def check_reads(job_id, job_list=None):
    """The tables lane `job_id`'s job reads only along a running `validates` edge (carried_edges): a check's read.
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
    read = {tables[edge["from"]] for edge in carried if edge["relation"] != VALIDATES and edge["from"] in tables}
    return checked - read


def load_cycle(platform=None, job_list=None, declaration=None):
    """A cycle of lanes here, each a producer of the next (producers), as [a, b, ..., a]; None without one. Dagster
    refuses a cycle among the lanes' ops (their asset job), so a real one is a contract error: one side reads the
    other's table at a pinned snapshot and says so in its `pinned_reads`."""
    platform = platform or contract()
    job_list = job_list or jobs()
    declaration = declaration or lakekeeper_declaration()
    here = lanes_here(platform, job_list)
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


# The catalog outbox's node in the pipeline graph: a node with an `emits` edge to it writes catalog.outbox_event rows.
OUTBOX_NODE = "outbox-catalog-event-fanout"


def emits_events(job_id, job_list=None):
    """Whether lane `job_id`'s job writes a node the pipeline graph says emits catalog outbox events (an `emits` edge
    from it to OUTBOX_NODE): the outbox relay starts after it as after a collector (root ADR-0636 §2; W130, the
    industrial-complex canonical load writes its row changes' events with the rows)."""
    graph = json.loads(GRAPH.read_text(encoding="utf-8"))
    edges = {edge["id"]: edge for edge in graph["edges"]}
    by_id = {entry["id"]: entry for entry in all_jobs(job_list or jobs())}
    written = {edges[e]["to"] for e in by_id.get(job_id, {}).get("pipeline_graph_edges", []) if e in edges}
    return any(edge["from"] in written and edge["to"] == OUTBOX_NODE and edge.get("relation") == "emits"
               for edge in graph["edges"])


def beat(lane):
    """(cron, timezone) of the lane's beat, from the pointer into its source contract: a file of
    infra/lakehouse/contracts, or `@<path>` of a file under the platform root (the V-World and HUB sweeps' beats live
    with their daily collection in the endpoint catalog, W123g), as source_secret_fields names a canonical file."""
    name, _, pointer = lane["beat"].partition("#")
    path = PLATFORM_ROOT / name[1:] if name.startswith("@") else LAKEHOUSE_CONTRACTS / name
    declared = resolve(json.loads(path.read_text(encoding="utf-8")), pointer)
    return declared["cron"], declared["timezone"]


def freshness_days(lane):
    """The days within which a collector's run must have read its source to the end, from the pointer into its source
    contract (`freshness`); None for a lane that states none."""
    if "freshness" not in lane:
        return None
    name, _, pointer = lane["freshness"].partition("#")
    days = resolve(json.loads((LAKEHOUSE_CONTRACTS / name).read_text(encoding="utf-8")), pointer)
    if isinstance(days, bool) or not isinstance(days, int) or days < 1:
        raise ValueError(f"{lane['freshness']} is not a whole number of days")
    return days


def unfetched_within_hours(lane):
    """The hours within which a listed file must be in Bronze (`files.unfetched_within_hours`, root ADR-0514 §3); None
    for a lane that states none."""
    return lane.get("files", {}).get("unfetched_within_hours")


def unfetched_late(summary, hours, now, fetching=frozenset(), task_prefix=""):
    """Per source of a plan's `unfetched` (per source: the files Bronze lacks of what it lists, each with its release,
    provider date and bytes), the files no run is fetching whose provider date is older than `hours` at `now`, an
    undated one counting as the oldest (root ADR-0514 §3): how many, their bytes and the oldest date. A file whose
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


def lane_role_arn(platform, lane):
    """The lane's run role, under the contract's run path, the only one Dagster may pass (infra/aws/collect.tf)."""
    return f"arn:aws:iam::{platform['account']['id']}:role{platform['ecs']['run_role_path']}{lane_role_name(platform, lane)}"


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
    kind (root ADR-0630 §4)."""
    return job(job_id, job_list)["dagster_group"]


# dagster-aws's per-run RunTask kwargs, laid over the launcher's own (0.29.27 ecs/launcher.py run_task_kwargs.update).
RUN_TASK_KWARGS_TAG = "ecs/run_task_kwargs"
# A job whose run commits as it goes (definitions/platform.definition.json commits_means): a run cut midway loses at
# most the unit in progress, so its load runs on Spot (run_tags; orchestration/tests/test_aws_run_capacity.py shows it).
AS_IT_GOES = "as_it_goes"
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
    a lane at a time, however it was started (root ADR-0630 §3). A lane that signs in with a login (is_login: the
    V-World account) is in that login's pool instead, so one run of every lane of the login at a time: the provider
    keeps one session of an account. A key that is no login (data.go.kr's service key) pools nothing: the provider
    limits each API on its own and a run paces each API it asks (root ADR-0629, addendum 2026-12-05 g), and no two
    lanes ask the same API."""
    keys = lane.get("secrets", [])
    if len(keys) > 1:
        raise ValueError(f"{job_id} asks with {len(keys)} provider keys; a run is in one pool (root ADR-0630)")
    return f"key/{keys[0]}" if keys and is_login(platform or contract(), keys[0]) else job_id


def run_tags(platform, job_id, lane, job_list=None):
    """The run's ECS task: the lane's role and size class, and its kind and lane labels. The lane's sensor and its job
    carry them (definitions.py). No time number: the platform's one ceiling is the instance's run monitoring
    (ADR-0623 §3)."""
    size = platform["collect"]["size_classes"][lane["size"]]
    tags = {
        "ecs/task_overrides": json.dumps({"taskRoleArn": lane_role_arn(platform, lane)}),
        "ecs/cpu": str(size["cpu"]),
        "ecs/memory": str(size["memory"]),
        KIND_TAG: kind(job_id, lane, job_list),
        LANE_TAG: job_id,
    }
    if "ephemeral_storage_gib" in size:
        # The task's own disk beyond Fargate's 20 GiB default (dagster-aws EcsRunLauncher reads this tag).
        tags["ecs/ephemeral_storage"] = str(size["ephemeral_storage_gib"])
    if started_by_inputs(lane) and job(job_id, job_list).get("commits") != AS_IT_GOES:
        # A load whose job commits once at its end cannot resume mid-way, so it runs on demand (contract
        # ecs.long_run_capacity_reason): a Spot reclaim spends a retry and repeats the whole load (2026-12-04: two
        # land loads cut about 50 minutes in). A load that commits as it goes stays on Spot as a collector does: the
        # run's retry resumes after its last commit (W136, 2026-12-11). A job that states no commits is on demand.
        tags[RUN_TASK_KWARGS_TAG] = json.dumps(
            {"capacityProviderStrategy": platform["ecs"]["long_run_capacity_provider_strategy"]})
    return tags


def files_run_tags(platform, job_id, lane, job_list=None):
    """The tags of a run of the lane's file partitions: the lane's, one priority below its own runs: a plan of its pool
    that waits goes before the next file, so a backlog of files (the V-World sweep's RAON archives, one run per file)
    delays a daily plan by one file at most (W123n). A failed file's step is retried by the lanes' one step retry
    (`step_retry`), which skips the files Bronze holds (root ADR-0623, 2026-12-03 W101e note)."""
    tags = {**run_tags(platform, job_id, lane, job_list), PRIORITY_TAG: "-1"}
    if lane["files"].get("task"):
        # A file run that waits on its own long task runs on demand, and its task with it (contract
        # ecs.long_run_capacity_reason): a Spot reclaim would cut the task under it.
        tags[RUN_TASK_KWARGS_TAG] = json.dumps({"capacityProviderStrategy": platform["ecs"]["long_run_capacity_provider_strategy"]})
    return tags


def step_retry(platform):
    """The one retry of every lane's step (contract `collect.step_retry`, root ADR-0623 2026-12-09 addendum), as
    Dagster's RetryPolicy arguments: the attempts, the base wait in seconds, and the names of its Backoff and Jitter.
    Dagster's run retries (dagster.yaml run_retries) start a failed run again, unless a step of it failed
    deterministically (deterministic_failure)."""
    retry = platform["collect"]["step_retry"]
    return {"max_retries": retry["max_retries"], "delay": retry["delay_seconds"], "backoff": retry["backoff"],
            "jitter": retry["jitter"]}


# A refusal of the command's inputs, which a retry with the same inputs refuses again: sysexits' EX_DATAERR, as
# foundation_publisher_core::refusal::REFUSED_EXIT_CODE (the same number; test_aws_collect_lane holds them together).
REFUSED_EXIT = 65
# How an OOM-killed command exits: SIGKILL, as Popen reports it (-9) and as a shell reports it (128 + 9).
OOM_KILLED = (-9, 137)


def retried_in_run(load, report):
    """Whether a failed step runs again within its run (the lane's RetryPolicy, step_retry): the lanes' one
    classification of a failure as passing or deterministic (coordinator 2026-12-11, root ADR-0623 addendum of that day).

    - The platform's: the command did not run (an AWS call before it failed: `report` is None), or a signal other than
      SIGKILL ended it (a lost worker's SIGTERM; a negative code), or it is not known how it exited. Retried.
    - An OOM kill (SIGKILL: OOM_KILLED): the same command in the same task size meets the same limit (W145, coordinator
      2026-12-15). Not retried; a larger size class is a contract change.
    - A refusal of its inputs (REFUSED_EXIT): the command says a retry refuses again. Not retried.
    - Any other exit of a load: not retried within the run. failed_again asks for the load again at the waiting
      cron's next tick, within the retry budget (FAILED_RUNS), and that is the retry a passing outage needs; within
      the run the RetryPolicy only ran a deterministic failure five times (2026-12-10..11: about 51 minutes a failed
      bake run, 81 such failures in a day, some 37 vCPU-h). A collector's is retried: nothing asks for it again before
      its next beat, and it resumes from the state it saved."""
    if report is None or report.code is None:
        return True
    if report.code in OOM_KILLED or report.code == REFUSED_EXIT:
        return False
    if report.code < 0:
        return True
    return not load


def step_failure(context, job_id, step, error, load, metadata=None):
    """The Failure a lane's step raises for `error` (NotReady, RunFailed): every step's one route into Dagster's
    RetryPolicy (W145). A failed run is retried in the run only as retried_in_run classifies it (`load`: whether the
    step is a load's); a lane that is not ready is not, since its inputs do not change in minutes. One that is not is a
    deterministic_failure. `metadata`: what the Failure carries (a run's memory facts, collect_lane.memory_facts)."""
    from dagster import Failure

    report = getattr(error, "report", None)
    if isinstance(error, RunFailed) and retried_in_run(load, report):
        return Failure(f"{job_id} {step}: {error}", allow_retries=True, metadata=metadata)
    return deterministic_failure(context, f"{job_id} {step}: {error}", metadata)


# Dagster's run tag that keeps its run retries (dagster.yaml run_retries) off a run whose step failed: read when the run
# fails, to set dagster/will_retry (dagster 1.13.27 _core/execution/retries.py auto_reexecution_should_retry_run).
NO_RUN_RETRY = {"dagster/retry_on_asset_or_op_failure": "false"}


def no_run_retry(context):
    """Keeps Dagster's run retry off this run (NO_RUN_RETRY): a step of it failed in a way a later run meets again.
    Dagster's run retry does not read a step's Failure(allow_retries=False); its own tag on the run is the switch."""
    context.instance.add_run_tags(context.run.run_id, NO_RUN_RETRY)


def deterministic_failure(context, message, metadata=None):
    """The Failure of a step that would meet the same stop again: its command broke its contract with the step (a report
    without what it owes, of another partition), or what it waits for does not come in minutes. Retried neither in the
    run (W145) nor by Dagster's run retries (no_run_retry, SSOT item 23, 2026-12-16): the lanes' one decision that a
    failure does not pass. A transient one does run again: in its run (step_retry), then as a new run."""
    from dagster import Failure

    no_run_retry(context)
    return Failure(message, allow_retries=False, metadata=metadata)


def state_prefix(platform, job_id):
    return f"{platform['collect']['state_prefix']}{job_id}/"


class Report(typing.NamedTuple):
    """What a launched command reported (definitions.py reads it from its Dagster Pipes messages): its outcome word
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
    # The command's peak resident memory in KiB, as the kernel counted it for the run's reaped commands (getrusage
    # RUSAGE_CHILDREN ru_maxrss, peak_rss_kib()); None when it did not run.
    peak_rss_kib: int | None = None
    # The memory in MiB of the ECS task the command ran in when that is a task of the lane's own (task_lane: its
    # `task` or `files.task`); None for the run's own task, whose memory is the lane's size class.
    memory_mib: int | None = None


# A run whose command's peak reaches this share of its task's memory is near its limit (root ADR-0574 §1 near: 80%).
NEAR_LIMIT_SHARE = 0.8


def peak_rss_kib():
    """The peak resident memory in KiB of the commands this process ran and reaped, as the kernel counted it (getrusage
    RUSAGE_CHILDREN ru_maxrss). collect reads it once its launcher has returned, whichever launcher it was handed
    (definitions.pipes_launcher, task_lane.session_launch in a task of its own, tile_lane.plain_launch)."""
    try:
        import resource
    except ImportError:  # Unix only: the run's container has it; a Windows laptop running the tests has no count.
        return None
    return resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss


def memory_facts(platform, lane, report, warn=None, job_id=None):
    """The run's memory beside its task's (root ADR-0574, W143): the command's peak resident memory and the memory of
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
        warn(f"{job_id}: its command peaked at {peak} MiB of its task's {memory} MiB, near its limit (root ADR-0574): "
             "its size is set from its runs' peak_rss_mib")
    return {"peak_rss_mib": peak, "task_memory_mib": memory, "near_memory_limit": near}


class RunFailed(Exception):
    """The vendor refused, or the command failed or reported a word no lane takes; the message holds no value. It
    carries the command's report when the command ran."""

    def __init__(self, message, report=None):
        super().__init__(message)
        self.report = report


class NotReady(Exception):
    """The lane asked its source nothing: what it waits for (a slot's name or the state), never a value. It carries
    the command's report when the command ran and said so (`ran`: definitions.py then materializes at the unchanged
    data version, root ADR-0616 §6 2026-12-02 addendum); before its command a lane asked nothing at all."""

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
        raise NotReady(f"the vendor's secret {answer['inert']} has no value yet (docs/runbooks/aws-platform.md)")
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


def declared_name(value):
    """An environment name as the contract gives it: the name, or `@<file>#<JSON pointer>` to it in another file
    under the platform root (the V-World credential names live only in the naming contract)."""
    if not value.startswith("@"):
        return value
    name, _, pointer = value[1:].partition("#")
    return resolve(json.loads((PLATFORM_ROOT / name).read_text(encoding="utf-8")), pointer)


def source_keys(client, platform, lane):
    """{env name: value} of the lane's source keys; NotReady names a slot that has no value yet, or a field of a
    slot of several values (collect.source_secret_fields) that it lacks. No message holds a value."""
    project = platform["tags"]["project"]
    fields = platform["collect"].get("source_secret_fields", {})
    found = {}
    for name in lane["secrets"]:
        slot = f"{project}/source/{platform['collect']['source_secrets'][name]}"
        try:
            value = client.get_secret_value(SecretId=slot)["SecretString"].strip()
        except client.exceptions.ResourceNotFoundException:
            value = ""
        if not value:
            raise NotReady(f"the source key slot {slot} has no value yet (docs/runbooks/aws-platform.md)")
        if name not in fields:
            found[name] = value
            continue
        try:
            values = json.loads(base64.b64decode(value, validate=True).decode("utf-8"))
        except (binascii.Error, UnicodeDecodeError, ValueError):
            values = None
        if not isinstance(values, dict):
            raise NotReady(f"the source key slot {slot} does not hold base64 of a JSON object "
                           "(docs/runbooks/aws-platform.md)")
        for field, env_name in fields[name].items():
            if not isinstance(values.get(field), str) or not values[field].strip():
                raise NotReady(f"the source key slot {slot} has no {field} (docs/runbooks/aws-platform.md)")
            found[declared_name(env_name)] = values[field]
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


def catalog_client(parameters, job_id, declaration=None, catalog=None):
    """{env name: value} of the lane's Lakekeeper client, read by `parameters` (an SSM client) in one GetParameters,
    or {} for a lane that holds no grant: the publisher is then in Lakekeeper mode (lakehouse_catalog::CatalogSettings).
    NotReady names the fields that are not there yet (an apply that has not written them)."""
    declaration = declaration or lakekeeper_declaration()
    if job_id not in declaration["lanes"]:
        return {}
    catalog = catalog or json.loads(LAKEKEEPER_CONTRACT.read_text(encoding="utf-8"))
    names = client_parameters(catalog["name"], job_id)
    answer = parameters.get_parameters(Names=list(names.values()), WithDecryption=True)
    found = {parameter["Name"]: parameter["Value"] for parameter in answer["Parameters"]}
    held = {field: found.get(name, "").strip() for field, name in names.items()}
    missing = [field for field, value in held.items() if not value]
    if missing:
        raise NotReady(f"the catalog client of {job_id} lacks {missing} under /{catalog['name']}/ (applied by "
                       "infra/aws-lakekeeper, docs/runbooks/lakekeeper.md)")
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
    """The foundation database as one of its roles (`runtime`, or `publisher`: the runtime role's rights and the
    publication revisions' INSERT, root ADR-0618 2026-12-09 addendum 2), over TLS."""
    secret = json.loads(client.get_secret_value(SecretId=platform["database"]["foundation"][f"{role}_secret"])["SecretString"])
    return "postgres://{}:{}@{}:{}/{}?sslmode=require".format(
        urllib.parse.quote(secret["username"], safe=""), urllib.parse.quote(secret["password"], safe=""),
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


# An attended run's reason for a full bake of a by-PNU lane (run-by-pnu-bake, root ADR-0635 B5): what the host's console
# request file was, a tag of the run a person starts (the Dagster job with the lane's run tags, ADR-0623 §4).
FULL_BAKE_REASON_TAG = "perfectory-platform/full-bake-reason"
# The PNU prefixes an attended full bake bakes first and alone (a 시도's two digits, comma-separated): the first publish
# of a lane taken over, one 시도 before every other (W129, coordinator 2026-12-16). The run bakes those shards of the new
# generation and publishes nothing; a run without the tag bakes the rest into the same generation and publishes it.
BAKE_PREFIXES_TAG = "perfectory-platform/bake-prefixes"
# The one 시도 (two digits) an attended run narrows its lane to, as <prefix>_SIDO, which a lane built whole reads (the
# place link: place_link_versions_build.rs, W149). Owner 2026-12-17: until January an AWS run a person starts covers one
# 시도 only.
SIDO_TAG = "perfectory-platform/sido"


def attended_environment(lane, tags):
    """What an attended run's tags give the lane's command: the reason for a full bake, the prefixes it bakes first and
    the one 시도 it narrows to, or nothing."""
    given = {"FORCE_FULL_REASON": (tags.get(FULL_BAKE_REASON_TAG) or "").strip(),
             "PREFIXES": (tags.get(BAKE_PREFIXES_TAG) or "").strip(),
             "SIDO": (tags.get(SIDO_TAG) or "").strip()}
    return {f"{lane['env_prefix']}_{name}": value for name, value in given.items() if value}


# A Silver load's re-derivation (root ADR-0120, 2026-12-10 addendum; owner 10-31: all data follows code changes). A
# lane's code version is the digest of the texts its run derives rows with (platform_files, code_version above), so a
# release that changes one starts the lane (definitions.CODE_CHANGED: Dagster's code_version_changed(), until the
# lane's sensor asks), and Dagster
# records it on each materialization (`dagster/code_version`). Until a run of the lane succeeds under its current
# version, its runs give that version to the shared plan (silver_load_plan::DERIVATION_ENV), which owes the newest
# upload of each provider file that no commit records under it besides what is new; the shared commit
# (silver_load_lane.TablePass) records each object as `{key}@{version}` and names the version in its summary. A run's
# success ends it: the plan's records of the version expire with their snapshots, and Dagster's do not.
DERIVATION_ENV = env_name("SILVER_LOAD_DERIVATION")


def derivation_environment(lane, versions):
    """The code version a Silver load lane's run re-derives under: `versions` are (the code version, the code version
    of its last materialization or None for none) of each asset the run selected. The lane's current version when one
    asset was materialized under another one; nothing for a lane that is no Silver load or has no code version, or
    whose assets were never materialized (its first load reads everything anyway)."""
    if not (lane.get("role") or "").startswith("silver-") or not started_by_inputs(lane):
        return {}
    changed = sorted({now for now, before in versions if now is not None and before is not None and before != now})
    return {DERIVATION_ENV: changed[0]} if changed else {}


# The one line of the publisher's DuckDB setup that says what each engine was given (its memory limit, read from the
# ECS task metadata endpoint on Fargate, its threads and spill ceiling): the evidence of a run killed for memory (W129).
ENGINE_LOG_FILTER = "foundation_publisher_silver::duckdb_parquet_stage=info"


def engine_log_environment():
    """The log filter that lets the DuckDB engine line reach the task's log."""
    return {"RUST_LOG": ENGINE_LOG_FILTER}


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


def basin_environment(prefix, basin):
    """The served Basin table a bake lane's vend answer names (infra/aws/r2-vend, root ADR-0564 §6-5 2026-12-10
    addendum): the table its packs still answer from, the snapshot they reflect and that table's metadata file, which
    the run's reader pair reaches alone. None for any other lane, and none once Basin is off (A9)."""
    if not basin:
        return {}
    return {f"{prefix}_BASIN_TABLE": basin["table"],
            f"{prefix}_BASIN_SNAPSHOT_ID": basin["snapshot"],
            f"{prefix}_BASIN_METADATA_LOCATION": basin["metadata_location"]}


def tile_environment(lane, credentials, refresh):
    """A tile lane's settings beyond its prefix's: its pairs on the tile derivatives bucket with the commands that renew
    them (`refresh`: {tile role: command}), the address the contract gives the tile gateway (a release names the
    public one for good), and the lane actor it records (contract collect.tile_lane_actor_id).
    None for any other lane."""
    if "tiles" not in lane:
        return {}
    held = credentials.get("tile_derivatives")
    if not held:
        raise RunFailed("the vendor gave the tile lane no tile derivatives pair")
    gateways = json.loads(R2_CONNECTIONS.read_text(encoding="utf-8"))
    prefix = lane["env_prefix"]
    env = {env_name("R2_TILE_DERIVATIVES_ACCOUNT_ID"): credentials["account_id"],
           env_name("R2_TILE_DERIVATIVES_ENDPOINT"): endpoint(credentials),
           env_name("R2_TILE_DERIVATIVES_BUCKET"): held["bucket"],
           env_name("R2_TILE_DERIVATIVES_REGION"): "auto",
           env_name("R2_TILE_DERIVATIVES_PREFIX"): TILE_RELEASE_ROOT,
           f"{prefix}_PUBLIC_TILES_BASE_URL": f"https://{gateways['vector_tile_gateway']['public_hostname']}",
           f"{prefix}_OPERATOR_STAFF_ID": contract()["collect"]["tile_lane_actor_id"]}
    for role, pair_name in TILE_ROLES.items():
        pair, name = held[pair_name], f"FOUNDATION_PLATFORM_TILE_DERIVATIVES_{pair_name.upper()}"
        env.update({f"{name}_ACCESS_KEY_ID": pair["access_key_id"], f"{name}_SECRET_ACCESS_KEY": pair["secret_access_key"],
                    f"{name}_SESSION_TOKEN": pair["session_token"], f"{name}_CREDENTIAL_PROCESS": refresh[role]})
    return env


# The map edit gateway's writer token as a lane names it (contract collect.source_secrets): a tile release that holds
# it records its fold.
MAP_EDIT_WRITE_TOKEN = env_name("MAP_EDIT_WRITE_TOKEN")


def work_environment(platform, lane):
    """The work store (contract collect.work_store, W140) for a lane that names a work/ prefix: the S3 bucket in the
    account's Region its run hands its intermediate files through, reached with its task role (infra/aws collect.tf)."""
    prefixes = [*lane["write_prefixes"], *lane.get("read_prefixes", [])]
    if not any(prefix.startswith("work/") for prefix in prefixes):
        return {}
    return {env_name("WORK_BUCKET"): platform["collect"]["work_store"]["bucket"],
            env_name("WORK_REGION"): platform["region"]}


def map_edit_environment(lane):
    """The map edit gateway's address the contract gives (r2-connections map_edit_gateway), for a lane that holds a
    token the gateway mints (collect.minted_source_secrets: the tile releases' writer, the ledger lane's reader);
    nothing for any other lane."""
    minted = json.loads(CONTRACT.read_text(encoding="utf-8"))["collect"].get("minted_source_secrets", {})
    if not any(minted.get(name, {}).get("gateway") == "map_edit_gateway" for name in lane.get("secrets", [])):
        return {}
    gateway = json.loads(R2_CONNECTIONS.read_text(encoding="utf-8"))["map_edit_gateway"]
    return {env_name("MAP_EDIT_GATEWAY_BASE_URL"): f"https://{gateway['public_hostname']}"}


def environment(lane, credentials, url, keys, work, refresh, reader_refresh=None):
    """The publisher's environment for one run; `refresh` and `reader_refresh` are the credential_process commands of
    its writer and reader pairs."""
    writer = credentials["writer"]
    prefix = lane["env_prefix"]
    env = {
        env_name("RUNTIME_ENV"): "production",
        env_name("EXECUTION_CONTEXT"): "service",
        # Its last line: time, peak RSS and bytes landed, measured as the host copy measures them.
        env_name("RUN_USAGE"): "1",
        # The version a build records and compares (root ADR-0653): its asset's, never one the binary computes.
        # A lane's task (task_lane.py) runs in an image without the baked versions: its run gives it the version.
        CODE_VERSION_ENV: os.environ.get(CODE_VERSION_ENV) or code_version(lane),
        env_name("BRONZE_OBJECT_STORAGE_DRIVER"): "r2",
        env_name("R2_LAKEHOUSE_ENDPOINT"): endpoint(credentials),
        env_name("R2_LAKEHOUSE_BUCKET"): credentials["bucket"],
        env_name("R2_LAKEHOUSE_REGION"): "auto",
        env_name("LAKEHOUSE_WRITER_ACCESS_KEY_ID"): writer["access_key_id"],
        env_name("LAKEHOUSE_WRITER_SECRET_ACCESS_KEY"): writer["secret_access_key"],
        env_name("LAKEHOUSE_WRITER_SESSION_TOKEN"): writer["session_token"],
        **reader_environment(credentials.get("reader"), reader_refresh),
        **basin_environment(prefix, credentials.get("basin")),
        CREDENTIAL_PROCESS_ENV: refresh,
        "DATABASE_URL": url,
        f"{prefix}_OUTPUT_DIR": str(work / "output"),
        f"{prefix}_STATE_DIR": str(work / "state"),
        f"{prefix}_LIVE_WRITE": "1",
    }
    for name in lane["work_dirs"]:
        env[f"{prefix}_{name}"] = str(work / name.lower())
    # Files of the release the command reads, as the host's job passes their paths (the parcel edition lane's
    # endpoint catalog): absolute paths under this code location's platform root.
    for name, relative in lane.get("platform_files", {}).items():
        env[f"{prefix}_{name}"] = str(PLATFORM_ROOT / relative)
    env.update({f"{prefix}_{name}": value for name, value in lane["environment"].items()})
    env.update(keys)
    return env


def task_of(lane):
    """The ECS task a lane's work runs in, or None: its whole run's (`task`, W135: the map tile bakes, whose tools only
    the tiles image holds) or its files' (`files.task`, root ADR-0170: the RAON archives)."""
    return lane.get("task") or lane.get("files", {}).get("task")


def command(lane, program=None, files=None, task=False):
    """The argv of the lane's command, of its files' command when `files` are given, or of its files' task's command
    (`files.task.command`, task_lane.py) with `task`."""
    program = program or os.environ.get("FOUNDATION_PLATFORM_PUBLISHER_BIN", PUBLISHER)
    name = lane["command"] if files is None else lane["files"]["task"]["command"] if task else lane["files"]["command"]
    return [*program, name] if isinstance(program, (list, tuple)) else [program, name]


def collect(job_id, run_id, secrets_client, parameters_client, lambda_client, log, launch, program=None,
            store_factory=object_store, files=None, task=False):
    """One run of lane `job_id`: {"outcome", "state_read", "state_written", "seconds", "report"}. With `files` (the
    provider files of the run's partitions), the run of the lane's files command (`files.command`) for them; with
    `task` too, of its files' task's command with that task's environment (task_lane.py, in the task).

    `launch(argv, env)` runs the command and returns its Report (definitions.py: through Dagster Pipes). A command
    that reported no outcome counts as `changed`, as job_specs.job_outcome reads the host's. NotReady when it asked
    nothing; RunFailed when the vendor refused or the command failed (after its state was saved); both carry the
    command's report when it ran."""
    platform = contract()
    lane = platform["collect"]["lanes"][job_id]
    credentials = vended(lambda_client, vendor_function(platform), job_id, run_id)
    keys = {**source_keys(secrets_client, platform, lane), **run_catalog_client(parameters_client, job_id)}
    url = database_url(secrets_client, platform, lane.get("database", "runtime"))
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
            if files is not None:
                env[f"{lane['env_prefix']}_FILE_IDS"] = ",".join(files)
            if task:
                env.update({f"{lane['env_prefix']}_{name}": value
                            for name, value in task_of(lane).get("environment", {}).items()})
            # The command's peak memory is read here, beside the one launch every launcher is called from, so no
            # launcher measures it or can leave it out (root ADR-0574, W143).
            report = launch(command(lane, program, files, task), unblank(env))._replace(peak_rss_kib=peak_rss_kib())
        finally:
            written = None
            if keeps_state and (digest(work / "state") != before or side == "host"):
                # Fresh keys: the run may have outlived the ones it started with.
                fresh = store_factory(vended(lambda_client, vendor_function(platform), job_id, run_id))
                written = save(fresh, bucket, prefix, run_id, work / "state")
                log(f"{job_id}: state saved as {written}")
        seconds = round((datetime.datetime.now(datetime.timezone.utc) - started).total_seconds(), 1)
    name = command(lane, ["publisher"], files, task)[-1]
    if report.failed:
        raise RunFailed(f"{name} failed after {seconds} s: {report.failed}", report)
    if report.waiting:
        raise NotReady(report.waiting, report)
    word = report.outcome or MATERIALIZES
    if word not in (MATERIALIZES, *QUIET):
        raise RunFailed(f"{name} reported {word} after {seconds} s", report)
    return {"outcome": word, "state_read": read_key, "state_written": written, "seconds": seconds, "report": report}


def quality():
    """The quality job's evaluation of the contracts' rules (scripts/ops/data-quality-check.py), loaded once."""
    if QUALITY_MODULE not in sys.modules:
        spec = importlib.util.spec_from_file_location(QUALITY_MODULE, QUALITY)
        module = importlib.util.module_from_spec(spec)
        sys.path.insert(0, str(QUALITY.parent))
        try:
            spec.loader.exec_module(module)
        finally:
            sys.path.remove(str(QUALITY.parent))
        sys.modules[QUALITY_MODULE] = module
    return sys.modules[QUALITY_MODULE]


def contract_checks(job_id, tables, parameters_client, latest, program=None, accounts=None):
    """[(table, check, passed, severity, metadata)] of the data contracts of `tables` (the Lakekeeper tables lane
    `job_id` writes): the quality job's own evaluation, read through the lane's catalog client by the publisher's
    `lakehouse-query`, with the checks every table carries (data-quality-check.check_table_health, table_health.py). Enforced from the first run (ERROR on a failure), since the host judged these contracts
    before their switch; the region rule only reports (WARN, root ADR-0609 2026-12-10 addendum). `latest` gives each check's newest evaluation, so a table whose snapshot and rules are
    those of its last count is not counted again. `accounts(table)` gives what the run's commits of a table said became
    of the rows they read (definitions.row_accounts), which the rows check holds each table to."""
    module = quality()
    paths = [CONTRACTS / f"{table}.odcs.yaml" for table in tables]
    ids = [module.contract_of(path)[0]["id"] for path in paths]
    first_checked = {contract_id: 0 for contract_id in ids}
    client = run_catalog_client(parameters_client, job_id)
    program = program or os.environ.get("FOUNDATION_PLATFORM_PUBLISHER_BIN", PUBLISHER)
    argv = [*program, "lakehouse-query"] if isinstance(program, (list, tuple)) else [program, "lakehouse-query"]
    found = []
    with tempfile.TemporaryDirectory(prefix=f"{job_id}-checks-") as work:
        # A table the lane rebuilds is judged on its branch, before it is published (publish_rebuilds).
        env = unblank({**os.environ, **client, env_name("LAKEHOUSE_QUERY_WORK"): work,
                       ALLOWED_TABLES_ENV: tables_setting(job_id), REBUILD_BRANCHES_ENV: rebuild_setting(job_id)})

        def run(lines, arguments):
            # Its stdout and stderr are its log, the step's log as they are; the answers are in the file it is given.
            subprocess.run([*argv, *arguments], input="".join(f"{line}\n" for line in lines), text=True, check=True,
                           timeout=1500, env=env)

        def read(queries):
            return module.lakehouse(queries, run=run)

        def publish(table, check, passed, severity, metadata):
            found.append((table, check, passed, severity, metadata))

        totals = module.new_totals()
        module.check_contracts(paths, totals, read=read, first_checked=first_checked, latest=latest,
                               judged_before=lambda _contract: True, publish=publish)
        if region_rule_here():
            module.check_region_codes(paths, totals, read=read, first_checked=first_checked, latest=latest,
                                      publish=publish)
        # The checks every table carries (root ADR-0609 addendum 2026-12-15): key, rows per 시도, resolution.
        module.check_table_health(paths, totals, read=read, latest=latest, publish=publish, accounts=accounts)
    return found


def publish_rebuilds(job_id, parameters_client, program=None, run=subprocess.run):
    """The declared rebuilds lane `job_id` wrote, published (the publisher's `lakehouse-rebuild-publish`: each branch
    audited and made the table's `main` in one commit, root ADR-0124 2026-12-15 addendum 5): one JSON record a table,
    [] for a lane that rebuilds nothing. Its contract step calls it once the contract passed on the branches. RunFailed
    when the command refused (an audit: `main` and the branch stay as they are, for the lane's next run)."""
    if not rebuild_branches(job_id):
        return []
    program = program or os.environ.get("FOUNDATION_PLATFORM_PUBLISHER_BIN", PUBLISHER)
    argv = [*program, PUBLISH_REBUILDS] if isinstance(program, (list, tuple)) else [program, PUBLISH_REBUILDS]
    env = unblank({**os.environ, **run_catalog_client(parameters_client, job_id), ALLOWED_TABLES_ENV: tables_setting(job_id),
                   REBUILD_BRANCHES_ENV: rebuild_setting(job_id)})
    done = run(argv, capture_output=True, text=True, check=False, timeout=900, env=env)
    if done.returncode != 0:
        raise RunFailed(f"{PUBLISH_REBUILDS} failed with code {done.returncode}: "
                        f"{redact((done.stdout or '') + (done.stderr or ''))[-2000:]}")
    return [json.loads(line) for line in done.stdout.splitlines() if line.startswith("{")]


# The publisher command that publishes a lane's declared rebuilds (lakehouse_rebuild_publish.rs).
PUBLISH_REBUILDS = "lakehouse-rebuild-publish"


def region_rule_here(declaration=None):
    """Whether the region rule runs here: the 법정동 code tables it reads are on the Lakekeeper catalog. Until their
    switch the rule is not declared on AWS and runs nowhere (the host's quality job is off, root ADR-0625)."""
    module = quality()
    tables = set((declaration or lakekeeper_declaration())["tables"])
    return {module.CODE_SNAPSHOT_TABLE, module.CODE_CHANGE_TABLE} <= tables


def ledger_exports(store, bucket):
    """The keys of the host's ledger exports (`<LEDGER_EXPORTS><date>-<source>.jsonl.gz`), in name order."""
    keys = []
    for page in store.get_paginator("list_objects_v2").paginate(Bucket=bucket, Prefix=LEDGER_EXPORTS):
        keys.extend(item["Key"] for item in page.get("Contents", []) if item["Key"].endswith(".jsonl.gz"))
    return sorted(keys)


def table_moves():
    """The names of the table groups that move once (config/table-moves.contract.json, which table_move.rs compiles in)."""
    return [move["name"] for move in json.loads(TABLE_MOVES.read_text(encoding="utf-8"))["moves"]]


def superseded_moves():
    """The exports a later group replaces (config/table-moves.contract.json `superseded`): the import passes them by,
    and they stay where they are (W135: the tile ledger's first export, refused on a PostGIS-era release)."""
    return set(json.loads(TABLE_MOVES.read_text(encoding="utf-8")).get("superseded", {}))


def import_ledger(run_id, secrets_client, lambda_client, log, program=None, store_factory=object_store, declaration=None,
                  moves=None, superseded=None):
    """The rollout's one-off (root ADR-0616 A4): every host ledger export into the AWS ledger, through the
    publisher's `import-bronze-ledger-rows`, which keeps every row already there (so a second run imports
    nothing). Returns the export keys; RunFailed on the first that does not import, and before any import while a
    source the declaration moves (ledger_sources) or a table group that moves (config/table-moves.contract.json) has
    no export yet (infra/aws/ledger-import.tf runs it only when ledger_sources or the importer changes, W126h). The
    host job bronze_ledger_export that wrote the exports retired with the host (W136, 2026-12-16) after writing every
    one; the step goes in its own pull request."""
    platform = contract()
    credentials = vended(lambda_client, vendor_function(platform), LEDGER_IMPORT, run_id)
    reader = credentials.get("reader")
    if not reader:
        raise RunFailed(f"the vendor gave {LEDGER_IMPORT} no read credential on {LEDGER_EXPORTS}")
    store = store_factory({**credentials, "writer": reader})
    passed_by = superseded_moves() if superseded is None else set(superseded)
    exports = [key for key in ledger_exports(store, credentials["bucket"])
               if key[len(LEDGER_EXPORTS) + 11:-len(".jsonl.gz")] not in passed_by]
    declared = {source for sources in (declaration or lakekeeper_declaration())["ledger_sources"].values() for source in sources}
    # The table groups that move once (config/table-moves.contract.json, W130): their exports are due as a source's.
    declared |= set(table_moves() if moves is None else moves)
    # `<date YYYY-MM-DD>-<source>.jsonl.gz`, as the publisher's bronze_ledger_move::exported_source reads it.
    missing = sorted(declared - {key[len(LEDGER_EXPORTS) + 11:-len(".jsonl.gz")] for key in exports})
    if missing:
        raise RunFailed(f"no export yet under {LEDGER_EXPORTS} of {', '.join(missing)}: the host job "
                        "bronze_ledger_export that wrote them retired (W136): a source the host never held needs no import")
    program = program or os.environ.get("FOUNDATION_PLATFORM_PUBLISHER_BIN", PUBLISHER)
    command = "import-bronze-ledger-rows"
    argv = [*program, command] if isinstance(program, (list, tuple)) else [program, command]
    base = {
        env_name("RUNTIME_ENV"): "production",
        env_name("EXECUTION_CONTEXT"): "service",
        env_name("R2_LAKEHOUSE_ENDPOINT"): endpoint(credentials),
        env_name("R2_LAKEHOUSE_BUCKET"): credentials["bucket"],
        env_name("R2_LAKEHOUSE_REGION"): "auto",
        **reader_environment(reader, credential_process(LEDGER_IMPORT, run_id, "reader")),
        # The publisher: the tile publication ledger's move writes publication revisions (W135).
        "DATABASE_URL": database_url(secrets_client, platform, "publisher"),
    }
    # The sources' exports first, then the table groups in the contract's order (config/table-moves.contract.json): a
    # group whose rows another's reference comes before it (orchestration/tests/test_table_move.py; W135: a reference
    # refused the tile ledger's first import on 2026-12-09, a group a later one could need).
    groups = table_moves() if moves is None else moves
    exports.sort(key=lambda key: (groups.index(group) + 1 if (group := key[len(LEDGER_EXPORTS) + 11:-len(".jsonl.gz")])
                                  in groups else 0, key))
    for key in exports:
        log(f"{LEDGER_IMPORT}: {key}")
        done = subprocess.run(argv, env={**os.environ, **base, env_name("LEDGER_IMPORT_OBJECT"): key},
                              stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, encoding="utf-8",
                              errors="replace", check=False)
        for line in done.stdout.splitlines():
            log(redact(line))
        if done.returncode != 0:
            raise RunFailed(f"{command} exited {done.returncode} on {key}")
    return exports


if __name__ == "__main__":
    import boto3

    _platform = contract()
    if len(sys.argv) == 2 and sys.argv[1] == "import-ledger":
        # The rollout's one-off task (infra/aws/ledger-import.tf): its role invokes only its own alias.
        _run = datetime.datetime.now(datetime.timezone.utc).strftime("rollout-%Y%m%dT%H%M%SZ")
        _imported = import_ledger(_run, boto3.client("secretsmanager", region_name=_platform["region"]),
                                  boto3.client("lambda", region_name=_platform["region"]), print)
        print(f"{LEDGER_IMPORT}: {len(_imported)} export(s) imported or already there")
        sys.exit(0)
    # credential-process <job id> <run id> [writer|reader]: the lane's role asks the vendor through its own alias.
    if len(sys.argv) not in (4, 5) or sys.argv[1] != CREDENTIAL_PROCESS or sys.argv[4:5] not in ([], *([r] for r in CREDENTIAL_ROLES)):
        sys.exit(f"usage: {sys.argv[0]} {CREDENTIAL_PROCESS} <job id> <run id> [{'|'.join(CREDENTIAL_ROLES)}] | import-ledger")
    _answer = vended(boto3.client("lambda", region_name=_platform["region"]), vendor_function(_platform), sys.argv[2],
                     sys.argv[3])
    print(json.dumps(credential_process_answer(_answer, sys.argv[4] if len(sys.argv) == 5 else "writer")))
