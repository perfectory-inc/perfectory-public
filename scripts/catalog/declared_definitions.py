#!/usr/bin/env python3
"""One declared definition per dataset group; every listed artifact is generated from them.

A definition file (a dataset folder's `platforms/foundation-platform/datasets/<layer>/<name>/dataset.definition.json`,
or `platforms/foundation-platform/jobs/<group>.definition.json` for a group that is not a dataset; schema
`scripts/catalog/definition.v1.schema.json`) holds every fact of one group of datasets: its
pipeline-graph nodes (the Dagster asset keys), the graph edges into them (their `deps`), the jobs that
materialize them (`aws_jobs`), and its by-PNU lane and published schemas. `platform.definition.json` holds what no group owns: each artifact's prose and
settings. The artifacts list their items sorted by id.

The generated artifacts (GENERATED) are not committed: `generate` writes them into the
tree where every reader has always found them. CI runs it after every checkout and the local hooks after
every checkout and merge. `check` holds that they generate and that git tracks none of them; `show` gives
an artifact at any commit, for the readers of history.

Standard library only, as every guard here: definition files are JSON, the YAML 1.2 subset.
"""

from __future__ import annotations

import argparse
import copy
import importlib.util
import json
import pathlib
import re
import subprocess
import sys
import tempfile

ROOT = pathlib.Path(__file__).resolve().parents[2]
SCHEMA = "scripts/catalog/definition.v1.schema.json"
DEFINITION = "foundation-platform.definition.v1"
PLATFORM_FILE = "platform.definition.json"
SUFFIX = ".definition.json"

JOBS = "platforms/foundation-platform/orchestration/jobs.v1.json"
GRAPH = "platforms/foundation-platform/docs/catalog/pipeline-graph.v1.json"
R2 = "platforms/foundation-platform/config/r2-connections.contract.json"
REGISTRY = "platforms/foundation-platform/contracts/schema-registry/registry.json"
MAP = "docs/data-pipeline-map.md"
ENDPOINTS = "platforms/foundation-platform/contracts/public-source-endpoint-catalog.v1.json"
EXAMPLE = "platforms/foundation-platform/docs/catalog/pipeline-graph.v1.example.json"
# The definitions that are not a dataset (repo overhaul v3): the platform file and every job group, in one flat folder.
JOB_DEFINITIONS = "platforms/foundation-platform/jobs"
# Where those were at older commits (`show` reads them): one flat folder, then the platform's own folder beside it.
OLD_DEFINITIONS = ("platforms/foundation-platform/definitions", "platforms/foundation-platform/platform/definitions")
# A dataset is a folder (repo overhaul v3): its definition is the folder's dataset.definition.json, its group the
# file's `group`.
DATASETS = "platforms/foundation-platform/datasets"
DATASET_FILE = "dataset.definition.json"
NAMING = "platforms/foundation-platform/config/naming.contract.json"
# What the Lakekeeper catalog holds: the tables of the components that have
# switched, each lane's grants on them and the Bronze sources whose ledger rows move with those lanes.
LAKEKEEPER = "platforms/foundation-platform/config/lakekeeper-declaration.v1.json"
LAKEKEEPER_SCHEMA = "foundation-platform.lakekeeper_declaration.v1"
# The tables one lane writes, released together: which of them carries the mark of all (`table_releases`).
TABLE_RELEASES = "platforms/foundation-platform/config/table-releases.v1.json"
TABLE_RELEASES_SCHEMA = "foundation-platform.table_releases.v1"
AWS = "platforms/foundation-platform/config/aws-platform.contract.json"
# The Seoul front door's doors: the origin hostname a gateway is asked on behind CloudFront.
CDN = "platforms/foundation-platform/config/cdn-front-door.contract.json"
# The platform's public hostnames as the Gongzzang app and its tests read them (SSOT item 7): each
# gateway's public_hostname from the connection contract and each door's origin_hostname, so no product file
# writes a hostname.
PLATFORM_HOSTS = "products/gongzzang/apps/web/lib/platform-hosts.json"
# The platform's public services, each with its one health read (coordinator 2026-12-19): what the edge probe asks
# and what its alarms watch (infra/aws/edge-probe.tf), so a new public hostname is watched without a hand list and
# one with no health declaration fails generating.
PUBLIC_SERVICES = "platforms/foundation-platform/config/public-services.v1.json"
DEPLOYS = "platforms/foundation-platform/config/worker-deploys.contract.json"
# The listing filters Gongzzang's web draws (SSOT item 4): the listing contract's properties
# that carry x-listing.filter, then the filter catalog's place attributes, the same ones the
# platform's list takes in a CQL2 filter (/v1/listings/queryables).
LISTING = "platforms/foundation-platform/config/listing.contract.json"
FILTER_CATALOG = "platforms/foundation-platform/config/filter-catalog.contract.json"
LISTING_FILTERS = "products/gongzzang/apps/web/lib/listings/listing-filters.json"
# The filters of the map's deals (the filter catalog's deals), which the web applies to what /v1/deals/cells answers.
DEAL_FILTERS = "products/gongzzang/apps/web/lib/deals/deal-filters.json"
# Deals and their price of a square metre, for the web's test of the price it works out itself (deal-price.sql's rule).
DEAL_PRICE_CASES = "products/gongzzang/apps/web/lib/deals/deal-price-cases.json"
DEAL_PRICE = "platforms/foundation-platform/config/deal-price-cases.json"
# The report vocabulary the report screens show (SSOT: the listing contract's x-listing.report, its codes and words,
# once): Gongzzang's report form and Dawneer's queue read it; the OpenAPI publishes the codes alone.
LISTING_REPORT_WEB = "products/gongzzang/apps/web/lib/listings/listing-report.json"
LISTING_REPORT_CONSOLE = "consoles/dawneer/web/src/lib/listing-report.json"
# The Korean name of each listing property and code Gongzzang shows (SSOT: the titles of the listing contract).
LISTING_WORDS = "products/gongzzang/apps/web/lib/listings/listing-words.json"
# The limits of a conversation both webs hold a member and staff to and say in words: the member service's OpenAPI, its
# lengths and counts and what it says of taking a message back and of a visit.
MEMBER_API = "platforms/foundation-platform/generated/openapi/member.v1.json"
TALK_LIMITS = "packages/ui/generated/talk-limits.json"
# How many runs the console's run-now of a lane starts, for the lanes whose tables are cut into 시도 (sido_partitions.py).
SIDO_LANES_CONSOLE = "consoles/dawneer/web/src/lib/sido-lanes.json"
# The lakehouse tables each job's run may touch: both ends of its edges that are tables.
# The run carries its list (an AWS lane's environment, a host unit's 50-lakehouse-tables.conf drop-in), and the
# publisher refuses any other table at its table loads and DuckDB relations (lakehouse-infrastructure AllowedTables).
JOB_TABLES = "platforms/foundation-platform/orchestration/job-tables.v1.json"
JOB_TABLES_SCHEMA = "foundation-platform.job_tables.v1"
# HUB family files: each entry is a Silver refresh lane whose definition is derived
# here, as its table and source contracts are in Rust (lakehouse-domain `hub_lane_family`).
FAMILY_CONTRACTS = "platforms/foundation-platform/contracts/lakehouse"
FAMILY_GLOB = "hub-lane-family-*.v1.json"
# The R2 prefixes of every AWS lane (SSOT item 35), which tofu and the Dagster code location read: a lane states its own,
# but a Silver refresh lane states none. Its are its source contract's, as the publisher compiles them in: the Bronze
# sources of its release (`silver_refresh.roles`, else `source`) and the work/ prefix it hands its export through
# (`handoff_prefix`), in the hand lane's contract whose `silver_refresh.lane` is its LANE, or every family entry's.
COLLECT_PREFIXES = "platforms/foundation-platform/config/collect-lane-prefixes.v1.json"
# The log groups the platform's read-only reader reads (contract reader; infra/aws check.tf, prod-check logs-query):
# the log group of every service the AWS contract's reader.reads names and the Lakekeeper catalog's; a service that
# declares a log group and is in neither reads nor withheld fails generating.
READER_LOG_GROUPS = "platforms/foundation-platform/config/reader-log-groups.v1.json"
LAKEKEEPER_PROD = "platforms/foundation-platform/config/lakekeeper-prod.contract.json"
# What every dataset folder (`datasets/<group>/<name>/dataset.yaml`) says, as the one program that reads them writes it
# (crates/lakehouse/dataset-folder): each folder's definition, and the lanes the folders make.
FOLDERS = "platforms/foundation-platform/config/dataset-folders.v1.json"
FOLDER_FILE = "dataset.yaml"
# The sections of the land document: each folder reads its tables by itself, so which tables a served file is made of is
# the folders' own `reads`, never written a second time.
SECTIONS_OF = "parcel/"
SECTION_FOLDERS = f"{DATASETS}/parcel"
SECTION_SURFACES = {"slow": "parcel-document", "daily": "parcel-daily-document", "unit": "parcel-units",
                    "unit_price": "parcel-unit-prices"}
# What every section reads besides its folder's tables: where the lands are and by which numbers the sources know them.
SECTION_DOOR = ("gold-place-id-registry", "gold-place-number", "silver-legal-dong-code-current")
SECTION_DOOR_VIA = "platforms/foundation-platform/crates/publisher/foundation-publisher-silver/src/place_door.rs"
SILVER_REFRESH = "run-silver-refresh"
FAMILY_LANE = "hub-lane-family"

# Every slot: the artifact, the path of the item collection in it, its shape (a list of objects
# keyed by `key`, or an object keyed by name) and the definition section that holds its items.
SLOTS = {
    # Every job is an AWS lane's (SSOT 19, 2026-12-16: the host's list was deleted with
    # the host).
    "aws_jobs": (JOBS, ("aws_jobs",), "list", "id", "aws_jobs"),
    "nodes": (GRAPH, ("nodes",), "list", "id", "assets"),
    "edges": (GRAPH, ("edges",), "list", "id", "dependencies"),
    "by_pnu_lanes": (R2, ("by_pnu_lanes",), "map", None, "by_pnu_lanes"),
    "subjects": (REGISTRY, ("subjects",), "list", "subject", "published_schemas"),
}
SECTIONS = {slot[4]: name for name, slot in SLOTS.items()}
SOURCE_ARTIFACTS = tuple(dict.fromkeys(slot[0] for slot in SLOTS.values()))
# Artifacts that were generated before this ADR: rendered from the generated sources by their own
# renderers, never a second implementation, and held to the committed bytes.
DERIVED_ARTIFACTS = (EXAMPLE, MAP, LAKEKEEPER, TABLE_RELEASES, JOB_TABLES, PLATFORM_HOSTS, PUBLIC_SERVICES, LISTING_FILTERS,
                     DEAL_FILTERS, DEAL_PRICE_CASES, LISTING_REPORT_WEB, LISTING_REPORT_CONSOLE, LISTING_WORDS, TALK_LIMITS,
                     SIDO_LANES_CONSOLE, COLLECT_PREFIXES, READER_LOG_GROUPS)
# Artifacts no definition section fills: the platform definition holds them whole. The naming registry
# is the one home of every kind of data name.
PLATFORM_ARTIFACTS = (NAMING,)


class DefinitionError(Exception):
    pass


def edge_id(edge):
    return f"{edge['from']}-to-{edge['to']}"


def kebab(name):
    return name.replace("_", "-")


# A table node's name is its data contract's (SSOT item 6): the node id is the table name in kebab
# case, and the table name is filled from the Rust contract artifact, never written.
TABLE_TYPES = ("silver_table", "gold_table")
TABLE_FIELDS = ("table_name",)
CONTRACTS_PATH = "platforms/foundation-platform/contracts/lakehouse/industrial_complex_lakehouse_contracts.json"


def table_ids(root):
    """{node id: table name} of every table the contract artifact under `root` declares; None without one (a commit
    from before its table nodes were derived)."""
    path = root / CONTRACTS_PATH
    if not path.exists():
        return None
    ids = {}
    for table in read_json(path)["contracts"]:
        node = kebab(table.replace(".", "-"))
        if node in ids:
            raise DefinitionError(f"{CONTRACTS_PATH}: {ids[node]} and {table} name the same node {node}")
        ids[node] = table
    return ids


def with_table_names(definitions, ids):
    """`definitions` with each table node's name filled from its contract (`table_ids`)."""
    for group, definition in definitions.items():
        for node in definition.get("assets", []):
            if node.get("type") not in TABLE_TYPES or "table_name" in node:
                continue
            table = (ids or {}).get(node["id"])
            if table is None:
                raise DefinitionError(f"{group}{SUFFIX}: table node {node['id']} is no data contract's table in kebab "
                                      f"case ({CONTRACTS_PATH}); name the node after its table")
            at_end = list(node).index("evidence_refs") + 1 if "evidence_refs" in node else len(node)
            fields = list(node.items())
            fields[at_end:at_end] = [("table_name", table)]
            node.clear()
            node.update(fields)
    return definitions


def read_json(path):
    return json.loads(pathlib.Path(path).read_text(encoding="utf-8"))


def dump(document):
    """The one spelling of a generated JSON file."""
    return json.dumps(document, ensure_ascii=False, indent=2) + "\n"


def at(document, path):
    for key in path:
        document = document[key]
    return document


def put(document, path, value):
    at(document, path[:-1])[path[-1]] = value


# --- generate: definitions -> artifacts --------------------------------------------------------


def generate(platform, definitions):
    """Artifact path -> parsed JSON, from the definitions."""
    if platform.get("definition") != DEFINITION:
        raise DefinitionError(f"{PLATFORM_FILE}: definition must be {DEFINITION}")
    owner = {name: {} for name in SLOTS}
    items = {name: {} for name in SLOTS}
    for group, definition in sorted(definitions.items()):
        if definition.get("definition") != DEFINITION or definition.get("group") != group:
            raise DefinitionError(f"{group}{SUFFIX}: definition must be {DEFINITION} and group {group}")
        unknown = set(definition) - {"definition", "group", "$schema", *SECTIONS}
        if unknown:
            raise DefinitionError(f"{group}{SUFFIX}: unknown sections {sorted(unknown)}")
        for section, name in SECTIONS.items():
            shape, key = SLOTS[name][2], SLOTS[name][3]
            held = definition.get(section, [] if shape == "list" else {})
            pairs = []
            if shape == "list":
                for item in held:
                    item = copy.deepcopy(item)
                    if name == "edges":
                        if "id" in item:
                            raise DefinitionError(f"{group}{SUFFIX}: an edge's id is `<from>-to-<to>`; do not write it")
                        item = {"id": edge_id(item), **item}
                    pairs.append((item[key], item))
            else:
                pairs = [(item_id, copy.deepcopy(item)) for item_id, item in held.items()]
            for item_id, item in pairs:
                if item_id in owner[name]:
                    raise DefinitionError(f"{name} {item_id}: in both {owner[name][item_id]} and {group}")
                owner[name][item_id] = group
                items[name][item_id] = item
    documents = copy.deepcopy(platform["artifacts"])
    for name, (path, where, shape, _key, _section) in SLOTS.items():
        ids = sorted(items[name])
        if shape == "list":
            put(documents[path], where, [items[name][i] for i in ids])
        else:
            put(documents[path], where, {i: items[name][i] for i in ids})
    naming_registry(documents[NAMING])
    return documents


SIZE = re.compile(r"([0-9]+)([KMG])")
SIZE_BYTES = {"K": 1 << 10, "M": 1 << 20, "G": 1 << 30}
def size_bytes(job_id, raw, field="memory_max"):
    match = SIZE.fullmatch(raw) if isinstance(raw, str) else None
    if not match:
        raise DefinitionError(f"job {job_id}: {field} {raw!r} is not a size like 512M or 4G")
    return int(match.group(1)) * SIZE_BYTES[match.group(2)]


DOMAIN = re.compile(r"[a-z0-9-]+(\.[a-z0-9-]+)+")


def naming_registry(naming):
    """G1: the naming registry holds one key per provider and one provider per domain.

    A provider id is a fixed key in the identifier grammar, at most `provider_id_max_length` characters
    and without `__` (it is the left half of a source id). Prevents what was once recorded:
    `rtmolitkr` was written in code alone, without a decision, and left 98 orphan objects (W106)."""
    grammar = re.compile(naming["identifier"]["pattern"])
    longest = naming["identifier"]["provider_id_max_length"]
    owner = {}
    for provider, entry in naming["providers"].items():
        if not grammar.fullmatch(provider) or "__" in provider or len(provider) > longest:
            raise DefinitionError(f"{NAMING}: provider id {provider!r} is outside the identifier grammar "
                                  f"{grammar.pattern}, longer than {longest}, or holds `__`")
        if not entry.get("domains") or not entry.get("display_name") or not entry.get("title_ko"):
            raise DefinitionError(f"{NAMING}: provider {provider} states its domains, display_name and title_ko")
        for domain in entry["domains"]:
            if not DOMAIN.fullmatch(domain):
                raise DefinitionError(f"{NAMING}: provider {provider}: {domain!r} is not a domain")
            if domain in owner:
                raise DefinitionError(f"{NAMING}: domain {domain} belongs to {owner[domain]} and {provider}")
            owner[domain] = provider
    namespaces = set(naming["namespaces"])
    for old, new in naming["renames"]["tables"].items():
        if new.split(".", 1)[0] not in namespaces:
            raise DefinitionError(f"{NAMING}: renames.tables {old} -> {new}: {new} is outside the namespaces {sorted(namespaces)}")
    for bucket, entry in naming["buckets"].items():
        suffix = f"-{entry['purpose']}-{entry['environment']}"
        if entry["environment"] not in ("prod", "dev") or not bucket.endswith(suffix) or not bucket[: -len(suffix)]:
            raise DefinitionError(f"{NAMING}: bucket {bucket} is not <owner>-<purpose>-<prod|dev>")
    live = set()
    for area, entry in naming["areas"].items():
        prefix = entry["prefix"]
        if entry["bucket"] not in naming["buckets"] or not prefix.endswith("/") or prefix.count("/") > 2:
            raise DefinitionError(f"{NAMING}: area {area}: a declared bucket and a top-level prefix")
        if entry["status"] == "live":
            if prefix.count("/") != 1:
                raise DefinitionError(f"{NAMING}: live area {area} is not a zone of the top level: {prefix}")
            live.add(prefix)
    for old, new in naming["renames"]["sources"].items():
        if old == new or old.partition("__")[0] != new.partition("__")[0] or new in naming["renames"]["sources"]:
            raise DefinitionError(f"{NAMING}: renames.sources {old} -> {new}: a renamed source keeps its provider "
                                  "(option K) and is renamed once, to an id not renamed again")
    return owner


def live_area(naming, key):
    """The live area `key` lies in, or None."""
    return next((area for area, entry in naming["areas"].items()
                 if entry["status"] == "live" and key.startswith(entry["prefix"])), None)


# Where a runtime or its configuration spells a data bucket (SSOT item 40): each name must be one NAMING declares,
# so a renamed or retired bucket fails here instead of at the first request.
BUCKET_SPELLINGS = (
    ("platforms/foundation-platform/crates/publisher/foundation-publisher-core/src/runtime_environment.rs",
     r'Self::\w+ => "([a-z0-9-]+-(?:prod|dev))"'),
    ("platforms/foundation-platform/config/lakekeeper-prod.contract.json", r'"bucket": "([^"]+)"'),
    ("platforms/foundation-platform/config/lakekeeper-canary.contract.json", r'"bucket": "([^"]+)"'),
    (AWS, r'"state_bucket": "([^"]+)"'),
    ("platforms/foundation-platform/.env.example", r"(?m)^FOUNDATION_PLATFORM_R2_\w+_BUCKET=(\S+)"),
    ("platforms/foundation-platform/.env.local.example", r"(?m)^FOUNDATION_PLATFORM_R2_\w+_BUCKET=(\S+)"),
)
WRANGLER_BUCKETS = ("platforms/foundation-platform/services/*/wrangler*.jsonc", r'"bucket_name": "([^"]+)"')


def bucket_spellings(root):
    """(file, bucket) for every bucket name BUCKET_SPELLINGS and the gateways' wrangler files spell; (file, None)
    when a BUCKET_SPELLINGS file spells none, so the list cannot go stale (a gateway may bind no bucket)."""
    found = []
    for path, pattern in BUCKET_SPELLINGS:
        names = re.findall(pattern, (root / path).read_text(encoding="utf-8"))
        found += [(path, name) for name in names] or [(path, None)]
    for wrangler in sorted(root.glob(WRANGLER_BUCKETS[0])):
        found += [(wrangler.relative_to(root).as_posix(), name)
                  for name in re.findall(WRANGLER_BUCKETS[1], wrangler.read_text(encoding="utf-8"))]
    return found


def naming_problems(root, documents):
    """G1 against the committed catalogs: every Bronze source id is `<provider>__<dataset>` of a declared
    provider whose domains name the endpoint's provider label, and every pipeline-graph table name is in
    a declared namespace or still on the rename work list."""
    naming = documents[NAMING]
    grammar = re.compile(naming["identifier"]["pattern"])
    owner = naming_registry(naming)
    problems = []
    declared = set()
    for endpoint in read_json(root / ENDPOINTS)["endpoints"]:
        slug = (endpoint.get("bronze") or {}).get("source_slug")
        if slug is None:
            continue
        declared.add(slug)
        if slug in naming["renames"]["sources"]:
            problems.append(f"{ENDPOINTS}: {endpoint['endpoint_slug']}: source id {slug} was renamed to "
                            f"{naming['renames']['sources'][slug]} by the Bronze epoch and is never declared again "
                            "")
        provider, sep, dataset = slug.partition("__")
        if not sep or provider not in naming["providers"] or not grammar.fullmatch(dataset):
            problems.append(f"{ENDPOINTS}: {endpoint['endpoint_slug']}: source id {slug} is not "
                            f"<declared provider>__<dataset> ({NAMING})")
        elif owner.get(endpoint["provider"]) != provider:
            problems.append(f"{ENDPOINTS}: {endpoint['endpoint_slug']}: provider label {endpoint['provider']} is not a "
                            f"domain of {provider} in {NAMING}")
    # Every prefix a consumer writes or serves lies in a live area (checked against the
    # one home). Prevents what round 2 found: the registry expected media/ while the writers wrote
    # onbid/media/, so allows_object_key_for_asset refused the real keys.
    r2 = documents[R2]
    consumers = {
        f"{R2} parcel_media.path_pattern": r2["parcel_media"]["path_pattern"],
        f"{R2} profile_gateway.object_key.root": r2["profile_gateway"]["object_key"]["root"] + "/",
        f"{R2} industrial_complex_documents.index_object": r2["industrial_complex_documents"]["index_object"],
        f"{R2} industrial_complex_documents.index_history_dir": r2["industrial_complex_documents"]["index_history_dir"] + "/",
    }
    onbid = "datasets/sources/data-go-kr-onbid/data-go-kr-onbid.contract.json"
    consumers[f"{onbid} media.object_prefix"] = (
        read_json(root / "platforms/foundation-platform" / onbid)["media"]["object_prefix"] + "/")
    aws = aws_contract(root)
    for lane, entry in aws["collect"]["lanes"].items():
        for index, prefix in enumerate(entry.get("write_prefixes", [])):
            consumers[f"aws-platform.contract.json collect.lanes.{lane}.write_prefixes[{index}]"] = prefix
    for where, key in consumers.items():
        if live_area(naming, key) is None:
            problems.append(f"{where}: {key} lies in no live area of {NAMING}")
    for path, bucket in bucket_spellings(root):
        if bucket is None:
            problems.append(f"{path}: spells no bucket any more; update BUCKET_SPELLINGS in {pathlib.Path(__file__).name}")
        elif bucket not in naming["buckets"]:
            problems.append(f"{path}: bucket {bucket} is not one of {NAMING} buckets")
    for old, new in naming["renames"]["sources"].items():
        if new not in declared:
            problems.append(f"{NAMING}: renames.sources {old} -> {new}: {new} is not a source id of {ENDPOINTS}")
    pending = set(naming["renames"]["tables"])
    for node in documents[GRAPH]["nodes"]:
        table = node.get("table_name")
        if table and table not in pending and table.split(".", 1)[0] not in naming["namespaces"]:
            problems.append(f"{GRAPH}: {node['id']}: table {table} is outside the namespaces {naming['namespaces']} "
                            "and not on the rename work list")
    return problems


# What an AWS-only job states: no field of a host unit, its schedule or its caps; a
# job that commits nothing (a read-only check) reads the start of each edge it carries and writes no end of one. Its
# commits (at_end runs on demand, as_it_goes on Fargate Spot: collect_lane.run_tags) and disk_max (its DuckDB stage's
# disk) are its lane's run's, not a host unit's (SSOT 19: every lane's job is an AWS-only one).
AWS_JOB_FIELDS = ("id", "dagster_group", "description", "pipeline_graph_edges", "commits", "expected_outcome", "started_by",
                  "disk_max")
AWS_JOB_COMMITS = ("nothing", "at_end", "as_it_goes")
AWS_JOB_REQUIRED = ("id", "dagster_group", "description", "pipeline_graph_edges", "started_by")
# What starts a job: its inputs (a load), or else its beat (a collector). SSOT item 5: said once, by its definition; the
# AWS lane of the same id states none (collect_lane.contract fills it in from the job list).
STARTED_BY = ("inputs", "schedule", "hand")
COMMITS_NOTHING = "nothing"
DAGSTER_GROUPS = ("gold", "silver", "collect", "operations")


def all_jobs(documents):
    """Every job (each an AWS lane's since the host was retired, SSOT 19): every job a graph-derived artifact reads."""
    return documents[JOBS].get("aws_jobs", [])


def reads_only(job):
    """Whether the job commits nothing: it reads the start of each edge it carries and writes none of their ends."""
    return job.get("commits") == COMMITS_NOTHING


# An edge the graph has switched off (its `status`): its code does not run, so it grants nothing, feeds nothing and
# names no table a run may touch (coordinator 2026-12-10, W134: lineage_stewardship's disabled overlap edge gave it
# select on silver.parcel_boundary, so the boundary load could not read the code tables without a cycle of lanes).
DISABLED = "disabled"


def carried_edges(job, edges):
    """The edges `job` carries that run: those the graph has, but not one it switched off (DISABLED)."""
    return [edges[edge] for edge in job["pipeline_graph_edges"]
            if edge in edges and edges[edge].get("status") != DISABLED]


def aws_jobs_checked(root, documents, aws):
    """Refuses an AWS-only job that is not one: a field of the host's, an edge the
    graph lacks, or no lane of its own; and a lane with no job (SSOT 19: every lane's job is in a definition's
    aws_jobs, the host's list was deleted with the host)."""
    edges = {edge["id"] for edge in documents[GRAPH]["edges"]}
    if "jobs" in documents[JOBS]:
        raise DefinitionError(f"{JOBS}: no jobs list since the host was retired (SSOT 19); a job is a definition's aws_jobs")
    lanes = (aws.get("collect") or {}).get("lanes") or {}
    listed = documents[JOBS].get("aws_jobs", [])
    for job in listed:
        job_id = job.get("id", "?")
        extra = sorted(set(job) - set(AWS_JOB_FIELDS))
        if extra:
            raise DefinitionError(f"{job_id}: an AWS-only job states no host field ({extra}); its lane is its run")
        missing = [name for name in AWS_JOB_REQUIRED if name not in job]
        if missing:
            raise DefinitionError(f"{job_id}: an AWS-only job states {missing}")
        if job["dagster_group"] not in DAGSTER_GROUPS:
            raise DefinitionError(f"{job_id}: dagster_group must be one of {list(DAGSTER_GROUPS)}")
        if job["started_by"] not in STARTED_BY:
            raise DefinitionError(f"{job_id}: started_by must be one of {list(STARTED_BY)}")
        outcome = job.get("expected_outcome") or {}
        if job["started_by"] == "inputs" and not (outcome.get("changes_within_hours")
                                                  or str(outcome.get("no_change_bound_reason") or "").strip()):
            raise DefinitionError(f"{job_id}: a load states how long it may go unchanged (expected_outcome."
                                  "changes_within_hours) or why no change is owed (no_change_bound_reason)")
        if job.get("commits", COMMITS_NOTHING) not in AWS_JOB_COMMITS:
            raise DefinitionError(f"{job_id}: an AWS-only job's commits is one of {list(AWS_JOB_COMMITS)} or absent")
        if "disk_max" in job:
            size_bytes(job_id, job["disk_max"], "disk_max")
        unknown = [edge for edge in job["pipeline_graph_edges"] if edge not in edges]
        if unknown:
            raise DefinitionError(f"{job_id}: pipeline-graph has no edge {unknown}")
        if lanes and lanes.get(job_id, {}).get("handover") != "none":
            raise DefinitionError(f"{job_id}: an AWS-only job is the job of a lane with no host copy "
                                  "(config/aws-platform.contract.json collect.lanes, same id, handover none)")
    for lane_id, lane in lanes.items():
        if "started_by" in lane:
            raise DefinitionError(f"{lane_id}: what starts a lane is its job's started_by (its definition, SSOT item 5), "
                                  "not the lane's (config/aws-platform.contract.json collect.lanes)")
    aws_only = {job.get("id") for job in listed}
    for lane_id in lanes:
        if lane_id not in aws_only:
            raise DefinitionError(f"{lane_id}: a lane's job is in a definition's aws_jobs, same id")


CATALOG_LAKEKEEPER = "lakekeeper"
# The groups whose jobs write tables: a collector feeds a table through Bronze, and the table's own load writes it.
TABLE_WRITER_GROUPS = ("silver", "gold")
# What a writer's contract step reads besides its own tables (contract_judge.py CODE_CHANGE_TABLE and
# CODE_SNAPSHOT_TABLE): the rows check counts a renumbered 시도 under its new code, the region rule reads the codes.
# A check's read, not an input: the run may touch them and its lane may select them, but no edge feeds it, so a new
# code release starts no lane (2026-12-19: the complex lane's rows check said the change table was "not read").
CHECK_READS = ("silver.legal_dong_code_change", "silver.legal_dong_code")


def writes_tables(job, edges, tables):
    """Whether `job` loads a table: a table writer whose carried edges feed one of `tables` (node ids)."""
    return (job.get("dagster_group") in TABLE_WRITER_GROUPS and not reads_only(job)
            and any(e["to"] in tables and e["relation"] == "feeds" for e in carried_edges(job, edges)))


# The node id suffix of a current table in the declaration; the table name is the artifact's.
CURRENT_SUFFIX = "#current"
CONTRACT_ARTIFACT = ROOT / "platforms/foundation-platform/contracts/lakehouse/industrial_complex_lakehouse_contracts.json"


def current_tables(tables):
    """{table: its current table} of `tables`, as the Rust contract artifact names them."""
    contracts = read_json(CONTRACT_ARTIFACT)["contracts"]
    return {table: contracts[table]["current_table"] for table in tables
            if table in contracts and contracts[table].get("current_table")}


def table_releases(lanes):
    """{the table that carries the release mark: the tables released with it} of the declaration's `lanes`: the tables
    one lane writes move their readers together (lakehouse-domain `table_release.rs`), and the first of them carries the
    mark. A table its lane writes alone carries its own and is not named."""
    released = {}
    for grants in lanes.values():
        written = grants.get("write", [])
        currents = set(current_tables(written).values())
        first, *others = [table for table in written if table not in currents] or [None]
        if others:
            released[first] = others
    return released


def lakekeeper_declaration(documents, aws):
    """What the Lakekeeper catalog holds, from the graph: never a hand list.

    - tables: the table nodes whose definition says `catalog: lakekeeper` (their component has switched), each written
      by a lane, but one whose every feed is `disabled`: nothing loads it any more, and it is held for what it keeps;
    - lanes: per AWS lane (config/aws-platform.contract.json collect.lanes, its job's id), `select` on every
      such table one of its job's edges starts from, and `write` on every such table its edges feed when the job
      is a table writer (dagster_group silver or gold): `write` names the table's load, one lane a table; and `mark` on every table it reads for the release mark alone (`table_releases`): no
      input of it, so its change starts nothing; a lane
      with none holds no client.
    """
    graph, jobs = documents[GRAPH], all_jobs(documents)
    nodes = {node["id"]: node for node in graph["nodes"]}
    edges = {edge["id"]: edge for edge in graph["edges"]}
    marked = [node for node in nodes.values() if node.get("catalog") == CATALOG_LAKEKEEPER]
    for node in marked:
        if node["type"] not in ("silver_table", "gold_table") or not node.get("table_name"):
            raise DefinitionError(f"{node['id']}: only a Silver or Gold table lives in the Lakekeeper catalog")
    held = {node["id"]: node["table_name"] for node in marked}
    fed = {node: {e.get("status") for e in graph["edges"] if e["to"] == node and e["relation"] == "feeds"} for node in held}
    kept = {table for node, table in held.items() if fed[node] == {"disabled"}}
    lanes_of = (aws.get("collect") or {}).get("lanes") or {}
    lanes = {}
    for job in jobs:
        carried = carried_edges(job, edges)
        writer = job.get("dagster_group") in TABLE_WRITER_GROUPS and not reads_only(job)
        grants = {
            "select": sorted({held[e["from"]] for e in carried if e["from"] in held}),
            "write": sorted({held[e["to"]] for e in carried if e["to"] in held and e["relation"] == "feeds" and writer}),
        }
        unheld = sorted({nodes[e["to"]]["table_name"] for e in carried if writer and e["relation"] == "feeds"
                         and nodes[e["to"]].get("table_name") and e["to"] not in held})
        if unheld and job["id"] in lanes_of:
            raise DefinitionError(f"{job['id']}: writes {unheld}, which no definition marks `catalog: {CATALOG_LAKEKEEPER}`: "
                                  "the reconciler would neither make the table nor grant the lane its write")
        if grants["write"]:
            grants["select"] = sorted({*grants["select"], *(t for t in CHECK_READS if t in held.values())})
        grants = {privilege: tables for privilege, tables in grants.items() if tables}
        if grants and job["id"] in lanes_of:
            lanes[job["id"]] = grants
    # A versioned table's current table is written by the commit that appends the table, in the same
    # lane, and read by every lane that reads the table (its current rows, wherever it stands at the reader's pin): the
    # contract artifact names it, and it is held and granted with its table, never listed by hand.
    current_of = current_tables(held.values())
    for grants in lanes.values():
        for privilege in ("select", "write"):
            if grants.get(privilege):
                grants[privilege] = sorted({*grants[privilege], *(current_of[t] for t in grants[privilege] if t in current_of)})
    marked_by = {table: first for first, others in table_releases(lanes).items() for table in others}
    for grants in lanes.values():
        read = {marked_by[table] for table in grants.get("select", []) if table in marked_by}
        if marks := sorted(read.difference(*grants.values())):
            grants["mark"] = marks
    held = {**held, **{f"{node}{CURRENT_SUFFIX}": current_of[table] for node, table in list(held.items()) if table in current_of}}
    written = {table for grants in lanes.values() for table in grants.get("write", [])}
    unwritten = sorted(set(held.values()) - written - kept - {current_of[t] for t in kept if t in current_of})
    if unwritten:
        raise DefinitionError(f"{unwritten}: a table of the Lakekeeper catalog that no AWS lane writes; its load "
                              "moves with it (a lane in config/aws-platform.contract.json)")
    return {"schema_version": LAKEKEEPER_SCHEMA,
            "generated_by": "scripts/catalog/declared_definitions.py; never edited, never committed",
            "tables": sorted(held.values()),
            "lanes": lanes}


def job_tables(documents, releases):
    """Per job, the lakehouse tables its running edges name (both ends that are tables, `carried_edges`) and those that
    carry their release marks (`releases`, table_releases): the one list its run may touch. A read only its code named
    (W109f found 124: the place-identity inputs, the 시군구 crosswalk's code change table, the land lanes' 시도 list)
    becomes an edge, or the run that makes it fails."""
    graph, jobs = documents[GRAPH], all_jobs(documents)
    tables = {node["id"]: node["table_name"] for node in graph["nodes"] if node.get("table_name")}
    edges = {edge["id"]: edge for edge in graph["edges"]}

    def ends(job, edge):
        return (edge["from"],) if reads_only(job) else (edge["from"], edge["to"])

    # A job that writes a versioned table also writes its current table, and a job that reads one reads its current
    # table: the commit keeps both, and a reader reads the current rows there.
    current_of = current_tables(tables.values())
    marked_by = {table: first for first, others in releases.items() for table in others}

    def touched(job):
        named = {tables[end] for edge in carried_edges(job, edges) for end in ends(job, edge) if end in tables}
        if writes_tables(job, edges, tables):
            named |= set(CHECK_READS) & set(tables.values())
        return sorted(named | {of[table] for of in (current_of, marked_by) for table in named if table in of})

    return {"schema_version": JOB_TABLES_SCHEMA,
            "generated_by": "scripts/catalog/declared_definitions.py; never edited, never committed",
            "jobs": {job["id"]: touched(job) for job in jobs}}


def load_module(name, path, search):
    sys.path.insert(0, str(search))
    try:
        spec = importlib.util.spec_from_file_location(name, path)
        module = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(module)
        return module
    finally:
        sys.path.remove(str(search))


def derived(root, documents, renderers_root=None):
    """The artifacts generated from the generated sources, by their own renderers
    (those under `renderers_root`; the tree's own when None)."""
    renderers_root = renderers_root or root
    catalog = renderers_root / "scripts/catalog"
    pipeline_map = load_module("render_pipeline_map", catalog / "render-pipeline-map.py", catalog)
    aws = aws_contract(root)
    aws_jobs_checked(root, documents, aws)
    front_door = read_json(root / CDN) if (root / CDN).is_file() else {"doors": {}}
    hosts = platform_hosts(documents, front_door, aws)
    declaration = lakekeeper_declaration(documents, aws)
    releases = table_releases(declaration["lanes"])
    return {
        # The API example is the graph itself (render-pipeline-map.py `EXAMPLE`).
        EXAMPLE: dump(documents[GRAPH]),
        MAP: pipeline_map.render(documents[GRAPH], read_json(root / ENDPOINTS)),
        LAKEKEEPER: dump(declaration),
        TABLE_RELEASES: dump({"schema_version": TABLE_RELEASES_SCHEMA, "generated_by": declaration["generated_by"],
                              "releases": releases}),
        JOB_TABLES: dump(job_tables(documents, releases)),
        PLATFORM_HOSTS: dump(hosts),
        PUBLIC_SERVICES: dump(public_services(hosts, read_json(root / DEPLOYS), aws)),
        LISTING_FILTERS: dump(listing_filters(read_json(root / LISTING), read_json(root / FILTER_CATALOG),
                                              root / "platforms" / "foundation-platform")),
        DEAL_FILTERS: dump({"$comment": f"Generated by scripts/catalog/declared_definitions.py from {FILTER_CATALOG} "
                                        "(deals); never edit.",
                            "filters": catalog_filters(read_json(root / FILTER_CATALOG)["deals"],
                                                       root / "platforms" / "foundation-platform")}),
        DEAL_PRICE_CASES: dump(read_json(root / DEAL_PRICE)),
        LISTING_REPORT_WEB: dump(listing_report(read_json(root / LISTING))),
        LISTING_WORDS: dump(listing_words(read_json(root / LISTING))),
        LISTING_REPORT_CONSOLE: dump(listing_report(read_json(root / LISTING))),
        SIDO_LANES_CONSOLE: dump(sido_lanes(aws, documents[JOBS])),
        COLLECT_PREFIXES: dump(collect_prefixes(aws)),
        READER_LOG_GROUPS: dump(reader_log_groups(aws, read_json(root / LAKEKEEPER_PROD)["name"])),
    }


def listing_report(contract):
    """The report vocabulary (LISTING_REPORT_WEB, LISTING_REPORT_CONSOLE): the listing contract's x-listing.report as
    it stands, its reasons and decisions in its order with their words, its memo limit and daily limit."""
    return {"$comment": f"Generated by scripts/catalog/declared_definitions.py from {LISTING} (x-listing.report); "
                        "never edit.", **contract["x-listing"]["report"]}


def listing_words(contract):
    """The names of a listing (LISTING_WORDS): `fields`, the title of each property that has one, and `values`, the
    title of each code under its property's name. A facility or a utility without a title is refused, and so is a name
    two properties say differently: a screen leaves out what it has no word for, and nobody would see it missing."""
    defs = contract["$defs"]
    fields, values = {}, {}
    for holder in [contract, *defs.values(), {"properties": contract["x-listing"]["computed"]}]:
        for name, schema in holder.get("properties", {}).items():
            listed = schema.get("items", schema)
            listed = defs[listed["$ref"].removeprefix("#/$defs/")] if "$ref" in listed else listed
            codes = {code["const"]: code["title"] for code in listed.get("oneOf", [])}
            for said, word in ((fields, schema.get("title")), (values, codes)):
                if word and said.setdefault(name, word) != word:
                    raise DefinitionError(f"{LISTING}: two properties named {name} have different titles")
    asked = [*defs["Facilities"]["properties"], *(n for n in defs["Parcel"]["properties"]
                                                  if n.endswith(("_available", "_connected")))]
    if untitled := [name for name in asked if name not in fields]:
        raise DefinitionError(f"{LISTING}: no title: {', '.join(untitled)}")
    return {"$comment": f"Generated by scripts/catalog/declared_definitions.py from {LISTING} (title); never edit.",
            "fields": fields, "values": values}


def web_files(root):
    """The files the webs read of what a service's OpenAPI document says. They are apart from `derived`: an older
    commit's document (`show`) may not say yet what they are made of, and that commit still gives the others."""
    return {TALK_LIMITS: dump(talk_limits(read_json(root / MEMBER_API)))}


def talk_limits(api):
    """The limits of a conversation (TALK_LIMITS), each where the member service's document states it."""
    fields = {name: api["components"]["schemas"][name]["properties"]
              for name in ("NewMessage", "SavedReplies", "NewConversationReport", "NewVisit")}
    operations = {operation["operationId"]: operation for path in api["paths"].values()
                  for operation in path.values() if isinstance(operation, dict)}
    saved = fields["SavedReplies"]["texts"]
    return {
        "$comment": f"Generated by scripts/catalog/declared_definitions.py from {MEMBER_API}; never edit.",
        "text": fields["NewMessage"]["text"]["maxLength"],
        "photos": fields["NewMessage"]["photo_ids"]["maxItems"],
        "replies": saved["maxItems"],
        "reply": saved["items"]["maxLength"],
        "memo": fields["NewConversationReport"]["memo"]["maxLength"],
        "place": fields["NewVisit"]["place"]["maxLength"],
        "unsendHours": operations["unsendMessage"]["x-within-hours"],
        "unsentKeptDays": operations["unsendMessage"]["x-kept-days"],
        "visitYears": operations["proposeVisit"]["x-within-years"],
    }


def sido_lanes(aws, jobs):
    """The lanes one run request starts once a 시도 (SIDO_LANES_CONSOLE), and how many 시도 that is. The rule is the code
    location's (collect_lane.in_one_run: a lane cut into 시도 that hands on what it read in the work store); its test
    holds this list to the lanes it runs so."""
    lanes = aws["collect"]["lanes"]
    return {"$comment": "Generated by scripts/catalog/declared_definitions.py from the AWS contract and the job list; never edit.",
            "runs": len(aws["collect"]["sido_partitions"]["codes"]),
            "lanes": sorted(job["id"] for job in jobs.get("aws_jobs", []) if job.get("commits") == "as_it_goes"
                            and lanes[job["id"]]["command"] == "run-gold-versions"
                            and any(prefix.startswith("work/") for prefix in [
                                *lanes[job["id"]]["write_prefixes"], *lanes[job["id"]].get("read_prefixes", [])]))}


def listing_filters(contract, catalog, platform_root):
    """The listing filters (LISTING_FILTERS): the listing contract's, in its order (each property with x-listing.filter,
    then what the service computes, x-listing.computed: its op, its value type, its values (its codes; a boolean's two)
    and its slider), then the filter catalog's place attributes (catalog_filters). A name in both is refused: each filter has
    one owner."""
    filters = []
    for name, schema in [*contract["properties"].items(), *contract["x-listing"].get("computed", {}).items()]:
        rule = schema.get("x-listing", {}).get("filter")
        if rule is None:
            continue
        codes = [code["const"] for code in schema.get("oneOf", [])]
        kind = "string" if codes else schema["type"]
        values = [True, False] if kind == "boolean" else codes
        filters.append({"name": name, "op": rule["op"], "type": kind, "description": schema["description"],
                        **({"values": values} if values else {}),
                        **({"slider": rule["slider"]} if "slider" in rule else {})})
    places = catalog_filters(catalog["places"], platform_root)
    for name in {place["name"] for place in places} & {listing["name"] for listing in filters}:
        raise DefinitionError(f"{name} is both a listing filter ({LISTING}) and a place attribute ({FILTER_CATALOG})")
    return {"$comment": f"Generated by scripts/catalog/declared_definitions.py from {LISTING} (x-listing.filter) and "
                        f"{FILTER_CATALOG} (places); never edit.", "filters": filters + places}


def catalog_filters(section, platform_root):
    """The filters of a section of the filter catalog, in its order: each one's x-filter op, its values (a boolean's
    two, or the codes of the contract its x-filter.values names) with their labels (that contract's names, or the
    x-filter.labels of the catalog's own values), and its slider."""
    filters = []
    for name, schema in section["properties"].items():
        rule = schema["x-filter"]
        labels = rule.get("labels", {})
        values = [True, False] if schema["type"] == "boolean" else list(labels)
        if "values" in rule:
            listed = json.loads((platform_root / rule["values"]).read_text(encoding="utf-8"))["categories"]
            values, labels = [entry["code"] for entry in listed], {entry["code"]: entry["name"] for entry in listed}
        filters.append({"name": name, "op": rule["op"], "type": schema["type"], "description": schema["description"],
                        **({"values": values} if values else {}), **({"labels": labels} if labels else {}),
                        **({"slider": rule["slider"]} if "slider" in rule else {})})
    return filters


def platform_hosts(documents, front_door, aws):
    """The hostnames a product reads (PLATFORM_HOSTS): `public` by gateway, `origin` by the gateway a front door
    stands before, `serving`, whether the data API's task runs,
    and `vector_tile_runtime_manifest`, the URL of the runtime manifest the tile gateway serves. A gateway is a top-level block of the connection contract
    or `by_pnu_lanes.<lane>`, named as cdn-front-door.contract.json names them; `api_edge` is the API platform's edge
    Worker (the platform contract's api_edge)."""
    r2 = documents[R2]
    public = {name: block["public_hostname"] for name, block in r2.items()
              if isinstance(block, dict) and isinstance(block.get("public_hostname"), str)}
    public.update({f"by_pnu_lanes.{lane}": block["public_hostname"] for lane, block in r2["by_pnu_lanes"].items()
                   if isinstance(block.get("public_hostname"), str)})
    if "api_edge" in aws:
        public["api_edge"] = aws["api_edge"]["hostname"]
    doors = front_door["doors"]
    return {
        "$comment": f"Generated by scripts/catalog/declared_definitions.py from {R2}, {CDN} and {AWS}; never edit.",
        "public": dict(sorted(public.items())),
        "origin": dict(sorted((door["gateway"], door["origin_hostname"]) for door in doors.values()
                              if "gateway" in door and "origin_hostname" in door)),
        # Whether the data API's task runs, so a product hides what it serves until it does.
        "serving": {"data_api": runs(aws.get("data_api", {}).get("service", {}))},
        "vector_tile_runtime_manifest": "https://{}{}".format(
            r2["vector_tile_gateway"]["public_hostname"], r2["vector_tile_gateway"]["runtime_manifest"]["path"]),
    }


def runs(service):
    """Whether a contract service runs: its scaling's minimum, or its fixed desired_count, above 0."""
    return service.get("scaling", {}).get("min_tasks", service.get("desired_count", 0)) > 0


def public_services(hosts, deploys, aws):
    """The platform's public services (PUBLIC_SERVICES), each with its one health read: every public hostname of
    PLATFORM_HOSTS is a service (the API edge's, one per API it routes to). A Worker's
    health is its deploy's smoke, an API's its own `health` ({path, status, and `sampled`: {lane, prefix} of a read by PNU}); a public hostname with none
    is refused, so a new public service cannot go unwatched. `enabled`: whether it serves now (an API with no task does
    not)."""
    smoke = {worker["gateway"]: {key: value for key, value in worker["smoke"].items() if key != "reason"}
             for worker in deploys["workers"]}

    def declared(health, where):
        if not isinstance(health, dict) or not isinstance(health.get("path"), str) or not isinstance(health.get("status"), int):
            raise DefinitionError(f"{where} declares no health ({{path, status}}): every public service has one")
        sampled = {"sampled": health["sampled"]} if "sampled" in health else {}
        return {"kind": "http", "path": health["path"], "status": health["status"], **sampled}

    services = {}
    for name, hostname in hosts["public"].items():
        if name == "api_edge":
            for api in aws["api_edge"]["apis"]:
                services[f"api_edge.{api}"] = {"hostname": hostname, "health": declared(aws[api].get("health"), f"{AWS} {api}"),
                                               "enabled": runs(aws[api]["service"])}
            continue
        if name not in smoke:
            raise DefinitionError(f"{name} serves {hostname}, but no Worker deploy of {DEPLOYS} declares its smoke: every "
                                  "public service has one health read")
        services[name] = {"hostname": hostname, "health": smoke[name], "enabled": True}
    return {"$comment": f"Generated by scripts/catalog/declared_definitions.py from {PLATFORM_HOSTS}'s sources, {DEPLOYS} "
                        f"(smoke) and the health of {AWS}; never edit.", "services": dict(sorted(services.items()))}


# --- files -------------------------------------------------------------------------------------


def definition_files(root):
    """{group: path} of every group's definition file under `root`: `<group>.definition.json` in JOB_DEFINITIONS and each
    dataset folder's DATASET_FILE, named by its `group`."""
    files = {path.name[: -len(SUFFIX)]: path for path in sorted((root / JOB_DEFINITIONS).glob(f"*{SUFFIX}"))
             if path.name != PLATFORM_FILE}
    for path in sorted((root / DATASETS).rglob(DATASET_FILE)):
        group = read_json(path).get("group")
        if not group or group in files:
            raise DefinitionError(f"{path.relative_to(root).as_posix()}: group {group!r} is missing or another file's too")
        files[group] = path
    # In file name order, as the flat directory read them: the generated artifacts list items in this order.
    return dict(sorted(files.items(), key=lambda item: item[0] + SUFFIX))


def dataset_folders(root):
    """FOLDERS of the tree `root`; no folder and no lane where it has none (a test's, or a commit from before it)."""
    return read_json(root / FOLDERS) if (root / FOLDERS).is_file() else {"folders": {}, "lanes": {}}


def tables_read(definition):
    """The tables a dataset folder's `definition` reads, its steps' too."""
    return {read["table"] for part in (definition, *definition.get("steps", {}).values())
            for read in part.get("reads", {}).values() if "table" in read}


def section_definitions(folders):
    """The sections of the land document: each is a surface fed by the tables its folder reads, and feeds its file. One job
    makes them all, each an asset of its own (collect_lane.sections)."""
    assets, dependencies = [], []
    for place, folder in sorted(folders.items()):
        if not place.startswith(SECTIONS_OF):
            continue
        definition, via = folder["definition"], [f"{DATASETS}/{place}/{FOLDER_FILE}"]
        section = f"parcel-section-{kebab(place.removeprefix(SECTIONS_OF))}"
        tables = {kebab(table.replace(".", "-")) for table in tables_read(definition)}
        assets.append({"id": section, "type": "serving_surface", "title": f"필지 {definition['title']}",
                       "description": "필지 문서의 갈래 하나. 폴더의 SQL 이 읽는 표의 지금 줄에서 셈한다.", "status": "implemented",
                       "owner": "foundation-platform", "evidence_refs": via, "surface_kind": "r2_baked_documents"})
        dependencies += [{"from": source, "to": target, "relation": "feeds", "status": "implemented", "via": by}
                         for source, target, by in [
                             *((table, section, via) for table in sorted(tables)),
                             *((table, section, [SECTION_DOOR_VIA]) for table in SECTION_DOOR if table not in tables),
                             (section, SECTION_SURFACES[definition["file"]], via)]]
    return {
        "definition": DEFINITION,
        "group": "parcel-sections",
        "assets": assets,
        "dependencies": dependencies,
        "aws_jobs": [{
            "id": "land_sections_sync",
            "dagster_group": "gold",
            "started_by": "inputs",
            # Each 시도's files are put as it is made; what a run that died left unmade is still owed.
            "commits": "as_it_goes",
            "description": (
                f"What the sources say of every land, the {len(assets)} sections of {SECTION_FOLDERS}: the publisher's "
                "sync-land-sections makes each section asked for from the rows its tables hold now and puts it into the "
                "land documents beside the others, a 시도 at a time. Of a section whose tables did not move nothing is "
                "written; of one whose did, the lands that changed; of one whose code did, every land. A section that "
                "cannot be made, or that far fewer lands would have, stays as it was with the day it had, and the others "
                "go on. `changed` when any document changed."),
            "pipeline_graph_edges": [f"{each['from']}-to-{each['to']}" for each in dependencies],
            "expected_outcome": {
                "changes_within_hours": None,
                "no_change_bound_reason": "Each section changes when its own sources do, some in a day and some in a year. "
                                          "That none is behind its tables is the asset reconciler's lag.",
            },
        }],
    }


# What a table of each provider's files is fed by, and what its load reads beside them, by the table read.
FOLDER_SOURCES = {
    "hub_release": ("source-building-hub-bulk",
                    "pnu composed at Silver by the Rust hub/VWorld export (export-*-silver-handoff, "
                    "standard_pnu_from_hub_register_codes), not a raw provider code"),
    "vworld_release": ("source-vworld-dataset",
                       "the PNU as the provider's file gives it, kept as given at Silver; parcels since merged, split or "
                       "recoded reach their place through the one place-id bridge at the Gold that reads them, not "
                       "resolved once at load"),
}
LAND_LOAD_VIA = ("platforms/foundation-platform/crates/publisher/foundation-publisher-silver/src/remote_lakehouse_job/"
                 "silver_refresh/land.rs")


# What a built table's SQL reads the place of a number through (folder["lane"]["reads"]).
PLACE_DOOR_VIA = "platforms/foundation-platform/crates/publisher/foundation-publisher-silver/src/place_door.rs"


def built_definition(place, folder):
    """The definition of a table a dataset folder builds from other tables, by its SQL or by a stage of the publisher: the
    table, its edges and its job."""
    said, lane = folder["definition"], folder["lane"]
    made_by, staged, by_sido = f"platforms/foundation-platform/{lane['made_by']}", "stage" in said, said["split"] == "sido"
    node, here = kebab(folder["table"].replace(".", "-")), f"{DATASETS}/{place}/{FOLDER_FILE}"
    edges = [{"from": kebab(table.replace(".", "-")), "to": node, "relation": "feeds", "status": "implemented",
              "via": [via], "description": description}
             for tables, via, description in (
                 (sorted(tables_read(said)), made_by if staged else here, f"{said['title']}: 지금 줄을 읽어 짓는다."),
                 (lane["reads"], PLACE_DOOR_VIA, f"{said['title']}: 원천이 적은 번호가 지금 어느 장소인지 읽는다."))
             for table in tables]
    return {
        "definition": DEFINITION,
        "group": lane["job"].replace("_", "-"),
        "assets": [{"id": node, "type": "gold_table", "title": said["title"], "description": said["row"],
                    "status": "implemented", "owner": "foundation-platform",
                    "evidence_refs": [here, made_by], "catalog": CATALOG_LAKEKEEPER}],
        "dependencies": edges,
        "aws_jobs": [{
            "id": lane["job"],
            "dagster_group": "gold",
            "started_by": "inputs",
            "description": (
                f"{folder['table']} ({said['title']}), built {'a 시도 at a time' if by_sido else 'whole'} by "
                f"{made_by if staged else f'the SQL of its folder ({place})'} in DuckDB inside the publisher "
                f"({lane['build']} through run-gold-versions): each table it reads at its pin, by its contract's current rows. "
                "The build appends the rows whose content moved and a removal marker for each key that left, in one commit"
                + (" a 시도; a 시도 a run left unbuilt is built by the next." if by_sido else ".")),
            # A stage that reads the shapes or the deals of a 시도 spills to its disk.
            **({"commits": "as_it_goes", "disk_max": "8G"} if by_sido else {}),
            "pipeline_graph_edges": [edge_id(edge) for edge in edges],
            "expected_outcome": {
                "changes_within_hours": None,
                "no_change_bound_reason": "Changes only when its inputs moved. That it is not behind them is the asset "
                                          "reconciler's lag.",
            },
        }],
    }


# Where the sources are listed, each with the group whose node the graph has it under (`source-<group>`).
ENDPOINTS = "platforms/foundation-platform/contracts/public-source-endpoint-catalog.v1.json"


def source_nodes(root):
    """{a source's slug: its group's node}."""
    listed = read_json(root / ENDPOINTS)["endpoints"] if (root / ENDPOINTS).is_file() else []
    return {each["bronze"]["source_slug"]: f"source-{kebab(each['group'])}" for each in listed}


def loaded_definition(place, folder, nodes):
    """The definition of a table a command of the publisher loads from a source's files: the table, its edges and, of one
    that is a lane, its job. A table another's run makes too (`run.with`) has no job: its edges are that one's."""
    said, command = folder["definition"], folder["definition"]["command"]
    node, run = kebab(folder["table"].replace(".", "-")), said["run"]
    lane = folder.get("lane")
    refreshes = command.startswith("export-")
    via, sources, edges = [command, *([SILVER_REFRESH] if refreshes else [])], {}, []
    for read in said["reads"].values():
        if "bronze" in read:
            sources.setdefault(nodes[read["bronze"]], []).append(read["bronze"])
    for source, slugs in sources.items():
        edges.append({"from": source, "to": node, "relation": "feeds", "status": "implemented", "via": via,
                      "source_slugs": slugs, "description": f"{said['title']}: 원천의 파일을 읽어 싣는다.",
                      **({"pnu_resolution": said["pnu_from"]} if "pnu_from" in said else {})})
    for read in said["reads"].values():
        if "table" in read:
            head = read.get("head_only", False)
            edges.append({"from": kebab(read["table"].replace(".", "-")), "to": node, "status": "implemented", "via": [command],
                          "relation": "validates" if head else "feeds",
                          "description": (f"{said['title']}: 가장 새 판의 번호만 읽는다. 이 표가 바뀌어도 다시 돌지 않는다." if head
                                          else f"{said['title']}: 원천의 줄을 옮길 때 지금 줄을 읽는다.")})
    definition = {
        "definition": DEFINITION,
        "group": (lane["job"] if lane else node).replace("_", "-"),
        "assets": [{"id": node, "type": "silver_table", "title": said["title"], "description": said["row"],
                    "status": "implemented", "owner": "foundation-platform",
                    "evidence_refs": [f"{DATASETS}/{place}/{FOLDER_FILE}"], "catalog": CATALOG_LAKEKEEPER}],
        "dependencies": edges,
    }
    if not lane:
        return definition
    hours = run.get("changes_within_hours")
    how = ("compares each release with the table's current rows, and appends the rows of the keys that changed and a removal "
           "marker for each key it no longer holds" if refreshes else "appends what the table does not record yet")
    definition["aws_jobs"] = [{
        "id": lane["job"],
        "dagster_group": "silver",
        "started_by": "inputs",
        **({"commits": "as_it_goes"} if refreshes else {}),
        **({"disk_max": run["disk_max"]} if "disk_max" in run else {}),
        "description": (f"Loads {folder['table']} ({said['title']}) from {', '.join(lane['sources'])} by {command}: {how}. "
                        "`unchanged` when its source has nothing newer."),
        "pipeline_graph_edges": [edge_id(edge) for edge in edges],
        "expected_outcome": {"changes_within_hours": hours, **(
            {"basis": f"the source puts a file up {said['covers']['every']}: the longest wait of its list, plus the days to "
                      f"collect and load ({place}/{FOLDER_FILE})."} if hours else
            {"no_change_bound_reason": "Changes only when its collector brought a file the table does not hold. That it is "
                                       "not behind its inputs is the asset reconciler's lag."})},
    }]
    return definition


def folder_definitions(folders, nodes):
    """group -> the definition of each table a dataset folder's lane makes: the table, its edges and its job."""
    definitions = {}
    for place, folder in folders.items():
        if "lane" not in folder:  # one another's run makes is below
            continue
        said, lane = folder["definition"], folder["lane"]
        if "build" in lane:
            definitions[lane["job"].replace("_", "-")] = built_definition(place, folder)
            continue
        if "command" in said:
            definition = loaded_definition(place, folder, nodes)
            definitions[definition["group"]] = definition
            continue
        source, pnu = FOLDER_SOURCES[said["stamps"]]
        node = kebab(folder["table"].replace(".", "-"))
        via = CROSSWALK_VIA if said["stamps"] == "hub_release" else LAND_LOAD_VIA
        # A source that puts up its daily changes too has its full files beside them.
        file = said["reads"].get("full") or said["reads"]["file"]
        hours = said["run"].get("changes_within_hours")
        edges = [{
            "from": source, "to": node, "relation": "feeds", "status": "implemented",
            "via": [lane["export"], SILVER_REFRESH], "source_slugs": lane["sources"],
            "description": f"{said['title']}({file['member']})에서 바뀐 열쇠의 줄만 덧붙인다.",
            # A building file's folder names no pnu: the load composes one of the lot's number, but of a file that names no
            # whole lot, whose reader joins a register's.
            **({"pnu_resolution": pnu} if "pnu" in said["columns"] or said["stamps"] == "hub_release" and not any(
                "parcel_of" in column for column in said["columns"].values()) else {}),
        }, *({
            "from": kebab(table.replace(".", "-")), "to": node, "relation": "feeds", "status": "implemented", "via": [via],
            "description": f"The load reads {table} at its pinned snapshot, to compose a lot's number or to know a whole release.",
        } for table in lane["reads"])]
        job = lane["job"]
        definitions[job.replace("_", "-")] = {
            "definition": DEFINITION,
            "group": job.replace("_", "-"),
            "assets": [{"id": node, "type": "silver_table", "title": said["title"], "description": said["row"],
                        "status": "implemented", "owner": "foundation-platform",
                        "evidence_refs": [f"{DATASETS}/{place}/{FOLDER_FILE}"], "catalog": CATALOG_LAKEKEEPER}],
            "dependencies": edges,
            "aws_jobs": [{
                "id": job,
                "dagster_group": "silver",
                "started_by": "inputs",
                # Each bucket of a release's keys is a commit of its own; a table compared in one piece is one commit.
                "commits": "at_end" if said["run"].get("compared_by") == 0 else "as_it_goes",
                "description": (
                    f"Silver refresh of {folder['table']} ({said['title']}): takes what its source ({lane['sources'][0]}) put up "
                    "since the newest release the table records, compares it with the table's current rows, and appends "
                    "the rows of the keys that changed and a removal marker for each key it no longer holds. `unchanged` "
                    "when there is no newer release."),
                "pipeline_graph_edges": [edge_id(edge) for edge in edges],
                "expected_outcome": {"changes_within_hours": hours, **(
                    {"basis": f"the source puts a file up {said['covers']['every']}: the longest wait of its list, plus the "
                              f"days to collect and load ({place}/{FOLDER_FILE})."} if hours else
                    {"no_change_bound_reason": "The source puts the same file up again and most hold nothing new, so an "
                                               "unchanged table is healthy. That it is not behind its files is the asset "
                                               "reconciler's lag."})},
            }],
        }
    for place, folder in folders.items():
        if "with" not in folder:
            continue
        # The run that makes the other table makes this one, so what feeds this one starts it too.
        made = next(each for each in folders.values() if each.get("table") == folder["with"])
        definition = loaded_definition(place, folder, nodes)
        definitions[definition["group"]] = definition
        job = definitions[made["lane"]["job"].replace("_", "-")]["aws_jobs"][0]
        job["pipeline_graph_edges"] += [edge_id(edge) for edge in definition["dependencies"]]
    return definitions


def read_definitions(root):
    """The platform file and every group's definition under `root`: the definition files, then one per HUB family
    lane (`family_definitions`) from the family files of the same tree, one per lane of a dataset folder
    (`folder_definitions`) and the land document's sections (`section_definitions`)."""
    platform = read_json(root / JOB_DEFINITIONS / PLATFORM_FILE)
    definitions = {}
    for group, path in definition_files(root).items():
        definition = read_json(path)
        definition.pop("$schema", None)
        definitions[group] = definition
    folders = dataset_folders(root)["folders"]
    for group, definition in folder_definitions(folders, source_nodes(root)).items():
        if group in definitions:
            raise DefinitionError(f"{group}{SUFFIX}: a dataset folder's definition is derived from its {FOLDER_FILE}; remove "
                                  "the file")
        definitions[group] = definition
    definitions["parcel-sections"] = section_definitions(folders)
    read = {edge["from"] for definition in definitions.values() for edge in definition.get("dependencies", ())}
    for folder in folders.values():
        # What another table's run makes beside it is only a contract while nothing reads it.
        node = kebab(folder["table"].replace(".", "-")) if "with" in folder else None
        if node and node not in read:
            definitions[node]["assets"][0]["status"] = "contract_only"
            for edge in definitions[node]["dependencies"]:
                edge["status"] = "partial"
    for group, definition in family_definitions(root / FAMILY_CONTRACTS, read).items():
        if group in definitions:
            raise DefinitionError(f"{group}{SUFFIX}: a HUB family lane's definition is derived from its family "
                                  "file entry; remove the file")
        definitions[group] = definition
    made = {asset["id"] for definition in definitions.values() for asset in definition.get("assets", ())}
    for place, folder in folders.items():
        for absent in folder["definition"].get("absent", ()):
            if "table" in absent and kebab(absent["table"].replace(".", "-")) not in made:
                raise DefinitionError(f"{place}/{FOLDER_FILE}: absent points at {absent['table']}, which no definition makes")
    return platform, with_table_names(definitions, table_ids(root))



# The tables the 시군구 crosswalk reads besides the change table (sigungu_crosswalk.rs CrosswalkPins): its
# declared table, whose newest build it composes through, and the code snapshots, whose newest a current build was made
# from. Every export that composes PNUs through it reads them, so each is an edge of its job.
CROSSWALK_INPUTS = ("silver-sigungu-crosswalk", "silver-legal-dong-code")
CROSSWALK_VIA = "platforms/foundation-platform/crates/publisher/foundation-publisher-silver/src/sigungu_crosswalk.rs"


def crosswalk_reads(target, status):
    """The crosswalk's reads of `target`'s export, as dependencies of the graph."""
    return [{
        "from": "silver-sigungu-crosswalk",
        "to": target,
        "relation": "feeds",
        "status": status,
        "via": [CROSSWALK_VIA],
        "description": "The export composes each PNU through the newest build of silver.sigungu_crosswalk, read at "
                       "its head.",
    }, {
        "from": "silver-legal-dong-code",
        "to": target,
        "relation": "feeds",
        "status": status,
        "via": [CROSSWALK_VIA],
        "description": "The export reads the newest code.go.kr full table to show the crosswalk build was made from "
                       "it.",
    }]

def family_definitions(contracts, read=frozenset()):
    """group -> the definitions the HUB family files make; `read` are the nodes some other definition reads: a lane's
    table is only a contract while nothing does.

    Each lane is a group of its own: its Silver table (asset) and the edge from the building HUB source
    (dependency). The family is one more group, `silver-refresh-hub-lane-family`: the one Silver
    refresh job that runs every lane in one run (the AWS lane `silver_refresh_hub_lane_family`), so the
    family holds one run, not one per lane. What the lanes share is each file's
    `defaults.job`, the same in every file.
    """
    definitions = {}
    edges, estimates, shared, files = [], [], None, []
    for path in sorted(pathlib.Path(contracts).glob(FAMILY_GLOB)):
        family = read_json(path)
        if shared is not None and family["defaults"]["job"] != shared:
            raise DefinitionError(f"{path.name}: defaults.job differs from the other family files; one job runs them all")
        shared = family["defaults"]["job"]
        files.append(f"{FAMILY_CONTRACTS}/{path.name}")
        for lane, entry in sorted(family["lanes"].items()):
            snake = lane.replace("-", "_")
            node = kebab(entry.get("table", f"silver.{snake}").replace(".", "-"))
            edges.append(f"source-building-hub-bulk-to-{node}")
            edges.append(f"silver-legal-dong-code-change-to-{node}")
            edges.extend(f"{crosswalk_input}-to-{node}" for crosswalk_input in CROSSWALK_INPUTS)
            estimates.append(entry["first_run"]["estimate_seconds"])
            table, carried = (("implemented", "implemented") if node in read else ("contract_only", "partial"))
            definitions[node] = {
                "definition": DEFINITION,
                "group": node,
                "assets": [{
                    "id": node,
                    "type": "silver_table",
                    "title": entry["title"],
                    "description": entry["description"],
                    "status": table,
                    "owner": "foundation-platform",
                    "evidence_refs": [f"{FAMILY_CONTRACTS}/{path.name}", family["decision"]],
                    # B2 of the Basin move: the family's tables and its run on AWS.
                    "catalog": CATALOG_LAKEKEEPER,
                }],
                "dependencies": [{
                    "from": "source-building-hub-bulk",
                    "to": node,
                    "relation": "feeds",
                    "status": carried,
                    "via": [
                        f"export-{lane}-silver-handoff",
                        "run-silver-refresh",
                    ],
                    "source_slugs": [f"hubgokr__{snake}"],
                    "description": (f"{entry['title']}({entry['inner_file'].removesuffix('.txt')}) "
                                    f"{entry['column_count']}칸을 바뀐 행만 append-only Silver 로 쌓는다"
                                    f"(HUB 가족 레인, {path.name})."),
                    "pnu_resolution": shared["pnu_resolution"],
                }, {
                    # A read only its code named until W109f: the export composes each PNU through
                    # the 시군구 crosswalk of the code change table (sigungu_crosswalk.rs).
                    "from": "silver-legal-dong-code-change",
                    "to": node,
                    "relation": "feeds",
                    "status": carried,
                    "via": ["platforms/foundation-platform/crates/publisher/foundation-publisher-silver/src/sigungu_crosswalk.rs"],
                    "description": ("The export composes each PNU through the 시군구 crosswalk of "
                                    "silver.legal_dong_code_change, proven against its history since the "
                                    "build."),
                }, *crosswalk_reads(node, carried)],
            }
    if not edges:
        return definitions
    definitions["silver-refresh-hub-lane-family"] = {
        "definition": DEFINITION,
        "group": "silver-refresh-hub-lane-family",
        "aws_jobs": [{
            "id": "silver_refresh_hub_lane_family",
            "dagster_group": "silver",
            "started_by": "inputs",
            # Each lane's release is its own commit and the next run resumes at the lane it did not finish.
            "commits": "as_it_goes",
            "description": (
                f"Silver refresh of the {len(estimates)} HUB family lanes ("
                f"{', '.join(files)}), one run for all, as the AWS lane of the same id (config/aws-platform.contract.json "
                "collect.lanes, handover none): for each lane in name order pick the newest "
                "complete hub.go.kr release in the Bronze ledger and, unless its table already records it or a newer one "
                "(seconds, nothing written), export it, compare it, in the publisher's DuckDB, with the table's current "
                "rows and append to main only the changed rows and a removal marker per row it no longer holds. "
                "The first lane that runs out of the run's time ends the run and the next run resumes it. "
                "`changed` when any lane changed."),
            "pipeline_graph_edges": edges,
            "expected_outcome": dict(shared["expected_outcome"]),
        }],
    }
    return definitions


def silver_refresh_sources(root):
    """{Silver refresh LANE: (its Bronze source slugs, its work/ handoff prefixes)}, from the contracts the publisher
    compiles in (lane.rs: a hand lane's file; lakehouse-domain hub_lane_family: a family entry's source is
    hubgokr__<id with _> and its handoff work/<that source>)."""
    contracts = root / FAMILY_CONTRACTS
    lanes = {}
    # A moved lane's contract sits in its dataset folder beside the definition.
    owned = [path for path in sorted((root / DATASETS).rglob("*.json")) if path.name != DATASET_FILE]
    for path in sorted(contracts.glob("*.json")) + owned:
        document = read_json(path)
        block = document.get("silver_refresh") if isinstance(document, dict) else None
        if not isinstance(block, dict) or "lane" not in block:
            continue
        if block["lane"] in lanes:
            raise DefinitionError(f"{path.relative_to(root).as_posix()}: silver_refresh.lane {block['lane']} is another contract's too")
        slugs = list(block["roles"].values()) if block.get("roles") else [document["source"].removeprefix("bronze/source=")]
        # A lane that lays the days' changes over a whole edition reads them from a source of their own.
        slugs += [block["changes_source"]] if block.get("changes_source") else []
        lanes[block["lane"]] = (slugs, [document["handoff_prefix"]] if document.get("handoff_prefix") else [])
    family = [f"hubgokr__{lane.replace('-', '_')}" for path in sorted(contracts.glob(FAMILY_GLOB)) for lane in read_json(path)["lanes"]]
    lanes[FAMILY_LANE] = (family, [f"work/{slug}" for slug in family])
    document = dataset_folders(root)
    for place, folder in document["folders"].items():
        if not folder.get("lane", {}).get("refreshes", "export" in folder.get("lane", {})):
            continue
        lane = document["lanes"][folder["lane"]["job"]]["environment"]["LANE"]
        if lane in lanes:
            raise DefinitionError(f"{DATASETS}/{place}: the lane {lane} is a contract's too")
        lanes[lane] = (folder["lane"]["sources"], [each for each in [folder["lane"]["handoff"]] if each])
    return lanes


def aws_contract(root):
    """config/aws-platform.contract.json with each Silver refresh lane's prefixes, which the lane does not state
    (COLLECT_PREFIXES), and the lanes of the dataset folders (FOLDERS) among the lanes; {} where the tree has none (a
    test's)."""
    if not (root / AWS).is_file():
        return {}
    aws = read_json(root / AWS)
    of_folders = dataset_folders(root)["lanes"]
    if twice := of_folders.keys() & aws["collect"]["lanes"].keys():
        raise DefinitionError(f"{AWS} collect.lanes: {', '.join(sorted(twice))} is a dataset folder's lane; remove the entry")
    aws["collect"]["lanes"].update(of_folders)
    sources = None
    for lane_id, lane in aws["collect"]["lanes"].items():
        if lane["command"] != SILVER_REFRESH:
            continue
        if "write_prefixes" in lane or "read_prefixes" in lane:
            raise DefinitionError(f"{AWS} collect.lanes.{lane_id}: a Silver refresh lane's prefixes are its source "
                                  "contract's (COLLECT_PREFIXES); it states none")
        sources = sources if sources is not None else silver_refresh_sources(root)
        name = lane.get("environment", {}).get("LANE")
        if name not in sources:
            raise DefinitionError(f"{AWS} collect.lanes.{lane_id}: LANE {name} is no Silver refresh lane of {FAMILY_CONTRACTS} "
                                  f"or {DATASETS}")
        slugs, handoffs = sources[name]
        lane["write_prefixes"] = sorted(f"{prefix}/" for prefix in handoffs)
        lane["read_prefixes"] = sorted({*(f"bronze/source={slug}/" for slug in slugs), *lane["write_prefixes"]})
    return aws


def collect_prefixes(aws):
    return {"$comment": f"Generated by scripts/catalog/declared_definitions.py from {AWS} collect.lanes and, for a Silver "
                        f"refresh lane, its source contract (SSOT item 35); never edit.",
            "lanes": {lane_id: {"write_prefixes": lane.get("write_prefixes", []), "read_prefixes": lane.get("read_prefixes", [])}
                      for lane_id, lane in sorted(aws.get("collect", {}).get("lanes", {}).items())}}


def reader_log_groups(aws, lakekeeper):
    """READER_LOG_GROUPS: the log group of every block of the AWS contract that reader.reads names (its own `log_group`,
    its task's or its service's) and the Lakekeeper catalog's (`/<name>`, and its database's). Deny by default: every block that declares a
    log group is named once, in reads or in withheld (a log that may name a person), so a new service's log is read
    only when someone decides so, and generating fails until it is decided."""
    reads, withheld = set(aws["reader"]["reads"]), set(aws["reader"]["withheld"])
    logs = {}
    for name, block in aws.items():
        if isinstance(block, dict):
            for holder in (block, block.get("task"), block.get("service")):
                if isinstance(holder, dict) and isinstance(holder.get("log_group"), str):
                    logs[name] = holder["log_group"]
    for problem, names in (("names in both reads and withheld", reads & withheld),
                           ("names no block that declares a log group", (reads | withheld) - set(logs)),
                           ("leaves undecided (name it in reads or withheld)", set(logs) - reads - withheld)):
        if names:
            raise DefinitionError(f"{AWS} reader {problem}: {', '.join(sorted(names))}")
    return {"$comment": f"Generated by scripts/catalog/declared_definitions.py from {AWS} and {LAKEKEEPER_PROD}; never edit.",
            "log_groups": sorted({f"/{lakekeeper}", f"/aws/rds/instance/{lakekeeper}/postgresql"} | {logs[name] for name in reads})}


GENERATED = (*SOURCE_ARTIFACTS, *PLATFORM_ARTIFACTS, *DERIVED_ARTIFACTS)


def artifacts(root):
    """Path -> text of every generated artifact, from the definitions under `root`."""
    documents = generate(*read_definitions(root))
    files = {path: dump(document) for path, document in documents.items()}
    files.update(derived(root, documents))
    files.update(web_files(root))
    return {path: files[path] for path in GENERATED}


def write_artifacts(out, files):
    for path, text in files.items():
        target = out / path
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(text, encoding="utf-8", newline="\n")


def with_generated(paths):
    """`paths` (a change's files) and, when it changes a definition or the generator, every generated
    artifact: a reader of an artifact is changed by what generates it (the CI selectors ask this). The lakehouse
    contracts are inputs too: the HUB family files and every Silver refresh source contract (COLLECT_PREFIXES)."""
    paths = set(paths)
    generator = ("scripts/catalog/declared_definitions.py", "scripts/catalog/definition.v1.schema.json", AWS,
                 LISTING)
    if any(path.startswith((JOB_DEFINITIONS + "/", DATASETS + "/", FAMILY_CONTRACTS + "/")) or path in generator for path in paths):
        paths |= set(GENERATED)
    return paths


def tracked(root, paths):
    listed = subprocess.run(["git", "-C", str(root), "ls-files", "--", *paths], capture_output=True,
                            text=True, check=True).stdout.split()
    return sorted(listed)


def check(root):
    """Problems; none when the definitions generate, git tracks no generated artifact, and the tree's
    copies (when present) are what the definitions generate now."""
    files = artifacts(root)
    problems = [f"{path}: generated from the definitions ({JOB_DEFINITIONS}, {DATASETS}); remove it from git: git rm --cached {path}"
                for path in tracked(root, GENERATED)]
    problems += naming_problems(root, {path: json.loads(text) for path, text in files.items() if path in (NAMING, GRAPH, R2)})
    for path in definition_files(root).values():
        for node in read_json(path).get("assets", []):
            written = [field for field in TABLE_FIELDS if field in node]
            if node.get("type") in TABLE_TYPES and written:
                problems.append(f"{path.relative_to(root).as_posix()}: {node['id']} writes {written}; a table node's name is its "
                                "data contract's, filled from the contract artifact (SSOT item 6): delete them")
    for path, text in files.items():
        target = root / path
        if target.exists() and target.read_bytes() != text.encode("utf-8"):
            problems.append(f"{path}: differs from what the definitions generate; edit the definition, then run "
                            "python3 scripts/catalog/declared_definitions.py generate")
    return problems


def _git(root, *args):
    return subprocess.run(["git", "-C", str(root), *args], capture_output=True, check=True).stdout


def _files(root, rev, directory, pattern="*", recursive=False):
    """{name: bytes} of the files directly in `directory` at `rev`, read by one `git cat-file --batch`:
    a `git show` per file made the schema-registry guard 22 s on CI (budget 15 s)."""
    listed = subprocess.run(["git", "-C", str(root), "ls-tree", *(["-r"] if recursive else []), f"{rev}:{directory}"],
                            capture_output=True, check=False)
    blobs = [(fields.split()[2], name) for fields, name in
             (line.split("\t", 1) for line in listed.stdout.decode().splitlines()) if fields.split()[1] == "blob" and pathlib.PurePosixPath(name).match(pattern)]
    if not blobs:
        return {}
    # A blob-less clone (CI's checkout) fetches each missing blob by itself on read: 84 round trips,
    # 18 s. `git diff` against the tree fetches every blob it needs in one request first.
    subprocess.run(["git", "-C", str(root), "diff", "--numstat", "--no-ext-diff", "--no-textconv", rev, "--", directory],
                   capture_output=True, check=False)
    out = _git_input(root, "".join(f"{oid}\n" for oid, _ in blobs).encode(), "cat-file", "--batch")
    files, at = {}, 0
    for _, name in blobs:
        header_end = out.index(b"\n", at)
        size = int(out[at:header_end].split()[2])
        files[name] = out[header_end + 1:header_end + 1 + size]
        at = header_end + 1 + size + 1
    return files


def _git_input(root, data, *args):
    return subprocess.run(["git", "-C", str(root), *args], input=data, capture_output=True, check=True).stdout


def show(root, rev, path):
    """The text of generated artifact `path` at commit `rev`: generated from that commit's definitions,
    or that commit's file before the definitions existed. Derived artifacts use this tree's renderers."""
    held_at = [directory for directory in (*OLD_DEFINITIONS, JOB_DEFINITIONS)
               if subprocess.run(["git", "-C", str(root), "cat-file", "-e", f"{rev}:{directory}"],
                                 capture_output=True, check=False).returncode == 0]
    if not held_at:
        return _git(root, "show", f"{rev}:{path}").decode("utf-8")
    with tempfile.TemporaryDirectory() as scratch:
        tree = pathlib.Path(scratch)
        (tree / JOB_DEFINITIONS).mkdir(parents=True)
        # An older commit's flat folders, and the platform file's own, read as the one flat jobs folder.
        for directory in held_at:
            for name, data in _files(root, rev, directory).items():
                (tree / JOB_DEFINITIONS / name).write_bytes(data)
        # Each dataset folder's definition and the lane contracts beside it (silver_refresh_sources reads both).
        for name, data in _files(root, rev, DATASETS, "*.json", recursive=True).items():
            (tree / DATASETS / name).parent.mkdir(parents=True, exist_ok=True)
            (tree / DATASETS / name).write_bytes(data)
        family = tree / FAMILY_CONTRACTS
        family.mkdir(parents=True)
        for name, data in _files(root, rev, FAMILY_CONTRACTS, "*.json").items():
            (family / name).write_bytes(data)
        # What the folders' yaml says, the contracts, and each source's group: a commit before one of them has none.
        for name in (FOLDERS, CONTRACTS_PATH, ENDPOINTS):
            held = subprocess.run(["git", "-C", str(root), "show", f"{rev}:{name}"], capture_output=True, check=False)
            if held.returncode == 0:
                (tree / name).parent.mkdir(parents=True, exist_ok=True)
                (tree / name).write_bytes(held.stdout)
        platform, definitions = read_definitions(tree)
        # That commit may still write a section deleted since, which `generate` refuses: it is read without it.
        documents = generate(platform, {group: {key: definition[key] for key in ("definition", "group", *SECTIONS) if key in definition}
                                        for group, definition in definitions.items()})
        if path in documents:
            return dump(documents[path])
        # Every contract of the platform's config the derived artifacts read (aws, the front door, the listing, the
        # Worker deploys, the filters, the land categories, ...) and every service's document, as that commit holds them.
        for directory in (pathlib.PurePosixPath(held).parent.as_posix() for held in (AWS, MEMBER_API)):
            (tree / directory).mkdir(parents=True, exist_ok=True)
            for name, data in _files(root, rev, directory, "*.json").items():
                (tree / directory / name).write_bytes(data)
        made = derived(tree, documents, renderers_root=root)
        return made[path] if path in made else web_files(tree)[path]


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("command", choices=("generate", "check", "show"))
    parser.add_argument("--root", type=pathlib.Path, default=ROOT)
    parser.add_argument("--out", type=pathlib.Path, help="generate: write under this root instead of --root")
    parser.add_argument("--rev", help="show: the commit")
    parser.add_argument("--path", help="show: the generated artifact")
    args = parser.parse_args(argv)
    root = args.root.resolve()
    try:
        if args.command == "generate":
            write_artifacts((args.out or root).resolve(), artifacts(root))
            return 0
        if args.command == "check":
            problems = check(root)
            for problem in problems:
                print(f"FAIL declared-definitions: {problem}", file=sys.stderr)
            return 1 if problems else 0
        if not args.rev or args.path not in GENERATED:
            parser.error(f"show needs --rev and --path, one of {GENERATED}")
        sys.stdout.buffer.write(show(root, args.rev, args.path).encode("utf-8"))
        return 0
    except DefinitionError as error:
        print(f"FAIL declared-definitions: {error}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
