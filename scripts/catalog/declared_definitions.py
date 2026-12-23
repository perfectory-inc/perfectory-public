#!/usr/bin/env python3
"""One declared definition per dataset group; every listed artifact is generated from them.

A definition file (a dataset folder's `platforms/foundation-platform/datasets/<layer>/<name>/dataset.definition.json`,
or `platforms/foundation-platform/jobs/<group>.definition.json` for a group that is not a dataset; schema
`scripts/catalog/definition.v1.schema.json`) holds every fact of one group of datasets: its
pipeline-graph nodes (the Dagster asset keys), the graph edges into them (their `deps`), the jobs that
materialize them (the systemd unit Dagster launches), and its by-PNU lane, published schemas and host
memory entries. `platform.definition.json` holds what no group owns: each artifact's prose and
settings, and the order the artifacts listed their items in before the flip (`order`): those keep
their places and every later item follows sorted by id, so adding one never edits that file.

The generated artifacts (GENERATED) are not committed: `generate` writes them into the
tree where every reader has always found them. CI runs it after every checkout, the local hooks after
every checkout and merge, and the host's admission computes them from the canonical commit with the
control checkout's own renderers (`--renderers-root`). `check` holds that they generate and that git
tracks none of them; `show` gives an artifact at any commit, for the readers of history. `split` is
the bootstrap that made the definitions from the committed artifacts.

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
MEMORY = "tools/host-memory-budget.contract.json"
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
LANE_INDEX = "platforms/foundation-platform/config/by-pnu-lane-index.v1.json"
NAMING = "platforms/foundation-platform/config/naming.contract.json"
# What the Lakekeeper catalog holds: the tables of the components that have
# switched, each lane's grants on them and the Bronze sources whose ledger rows move with those lanes.
LAKEKEEPER = "platforms/foundation-platform/config/lakekeeper-declaration.v1.json"
LAKEKEEPER_SCHEMA = "foundation-platform.lakekeeper_declaration.v1"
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
# The report vocabulary the report screens show (SSOT: the listing contract's x-listing.report, its codes and words,
# once): Gongzzang's report form and Dawneer's queue read it; the OpenAPI publishes the codes alone.
LISTING_REPORT_WEB = "products/gongzzang/apps/web/lib/listings/listing-report.json"
LISTING_REPORT_CONSOLE = "consoles/dawneer/web/src/lib/listing-report.json"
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
LANE_INDEX_SCHEMA = "foundation-platform.by_pnu_lane_index.v1"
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
# Sections no artifact holds: their one reader reads the definitions themselves. `asset_checks`: the
# Dagster code location attaches each to its asset (orchestration/deploy/asset_checks.py).
READ_IN_PLACE = ("asset_checks",)
SOURCE_ARTIFACTS = tuple(dict.fromkeys(slot[0] for slot in SLOTS.values()))
# Artifacts that were generated before this ADR: rendered from the generated sources by their own
# renderers, never a second implementation, and held to the committed bytes.
DERIVED_ARTIFACTS = (EXAMPLE, MAP, LANE_INDEX, LAKEKEEPER, JOB_TABLES, PLATFORM_HOSTS, PUBLIC_SERVICES, LISTING_FILTERS,
                     LISTING_REPORT_WEB, LISTING_REPORT_CONSOLE, SIDO_LANES_CONSOLE, COLLECT_PREFIXES, READER_LOG_GROUPS)
# Artifacts no definition section fills: the platform definition holds them whole. The naming registry
# is the one home of every kind of data name.
PLATFORM_ARTIFACTS = (NAMING, MEMORY)


class DefinitionError(Exception):
    pass


def edge_id(edge):
    return f"{edge['from']}-to-{edge['to']}"


def kebab(name):
    return name.replace("_", "-")


# A table node's name is its data contract's (SSOT item 6): the node id is the table name in kebab
# case, and the table name and its runtime binding are filled from the Rust contract artifact, never written.
TABLE_TYPES = ("silver_table", "gold_table", "intelligence_table")
TABLE_FIELDS = ("table_name", "runtime_bindings")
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
    """`definitions` with each table node's name and binding filled from its contract (`table_ids`)."""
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
            fields[at_end:at_end] = [("table_name", table),
                                     ("runtime_bindings", [{"kind": "lakehouse_contract", "value": table}])]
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


# --- split: committed artifacts -> definitions -------------------------------------------------


def items_of(documents, name):
    path, shape, key = SLOTS[name][1], SLOTS[name][2], SLOTS[name][3]
    # A list written before its slot existed has none of it (the AWS-only jobs).
    found = at(documents[SLOTS[name][0]], path) if path[0] in documents[SLOTS[name][0]] else []
    if shape == "list":
        if not isinstance(found, list) or not all(isinstance(item, dict) and key in item for item in found):
            raise DefinitionError(f"{SLOTS[name][0]} {'.'.join(path)}: a list of objects each with `{key}`")
        ids = [item[key] for item in found]
        return ids, dict(zip(ids, found, strict=True)), len(ids) != len(set(ids))
    if not isinstance(found, dict):
        raise DefinitionError(f"{SLOTS[name][0]} {'.'.join(path)}: an object keyed by name")
    return list(found), dict(found), False


def groups_of(documents):
    """Group name per item, from what the items already say (the bootstrap grouping).

    A by-PNU lane's group holds its lane line, its serving node, its Gold node and its published
    schema. A job joins the group of the first node it writes that has one, else its own. A node is
    in the group of the first job that writes it, else its own. An edge is in the group of the
    first job that carries it, else the group of the node it ends at. A memory entry is its job's.
    """
    lanes, _, _ = items_of(documents, "by_pnu_lanes")
    node_ids, nodes, _ = items_of(documents, "nodes")
    edge_ids, edges, _ = items_of(documents, "edges")
    job_ids, jobs, _ = items_of(documents, "jobs")
    subject_ids, _, _ = items_of(documents, "subjects")
    memory_ids, _, _ = items_of(documents, "host_memory")

    node_group = {}
    for lane in lanes:
        for node_id in (f"{lane}-by-pnu-section-packs", f"gold-{lane}"):
            if node_id in nodes:
                node_group.setdefault(node_id, lane)
    writes = {job_id: [edges[e]["to"] for e in jobs[job_id].get("pipeline_graph_edges", []) if e in edges]
              for job_id in job_ids}
    job_group = {}
    for job_id in job_ids:
        job_group[job_id] = next((node_group[n] for n in writes[job_id] if n in node_group), kebab(job_id))
    for job_id in job_ids:
        for node_id in writes[job_id]:
            node_group.setdefault(node_id, job_group[job_id])
    for node_id in node_ids:
        node_group.setdefault(node_id, node_id)
    edge_group = {}
    for job_id in job_ids:
        for e in jobs[job_id].get("pipeline_graph_edges", []):
            if e in edges:
                edge_group.setdefault(e, job_group[job_id])
    for e in edge_ids:
        edge_group.setdefault(e, node_group.get(edges[e]["to"], edges[e]["to"]))
    by_subject = {f"foundation-platform.{lane.replace('-', '_')}_by_pnu": lane for lane in lanes}
    return {
        "jobs": job_group,
        "nodes": node_group,
        "edges": edge_group,
        "by_pnu_lanes": {lane: lane for lane in lanes},
        "host_memory": {job_id: job_group.get(job_id, kebab(job_id)) for job_id in memory_ids},
        "subjects": {s: by_subject.get(s, s.removeprefix("foundation-platform.").replace("_", "-"))
                     for s in subject_ids},
    }


def split(documents):
    """The definitions that generate `documents` (artifact path -> parsed JSON)."""
    groups = groups_of(documents)
    definitions = {}
    # The coordinates here are the artifacts' runtime extents, each with its `*_review` line; the file
    # marker says so to scripts/guard/public-fixture-safety.py, whose line marker a JSON array splits.
    platform = {"definition": DEFINITION,
                "$comment": "public-repository-safety: reviewed-runtime-coordinate-inputs (the configured extents of the artifacts below, not places)",
                "artifacts": {}, "order": {}}
    for path in SOURCE_ARTIFACTS:
        platform["artifacts"][path] = copy.deepcopy(documents[path])
    for name, (path, where, shape, _key, section) in SLOTS.items():
        ids, items, duplicated = items_of(documents, name)
        if duplicated:
            raise DefinitionError(f"{path} {'.'.join(where)}: an id is listed twice; one definition owns one id")
        put(platform["artifacts"][path], where, None)
        platform["order"][name] = ids
        for item_id in ids:
            item = copy.deepcopy(items[item_id])
            if name == "edges":
                if item["id"] != edge_id(item):
                    raise DefinitionError(f"{path}: edge {item['id']} is not named `<from>-to-<to>` ({edge_id(item)})")
                del item["id"]
            if name == "nodes" and item.get("type") in TABLE_TYPES:
                for field in TABLE_FIELDS:
                    item.pop(field, None)
            group = groups[name][item_id]
            definition = definitions.setdefault(group, {"definition": DEFINITION, "group": group})
            if shape == "list":
                definition.setdefault(section, []).append(item)
            else:
                definition.setdefault(section, {})[item_id] = item
    return platform, definitions


# --- generate: definitions -> artifacts --------------------------------------------------------


def generate(platform, definitions, ordered=True):
    """Artifact path -> parsed JSON, from the definitions. Without `ordered`, items sort by id."""
    if platform.get("definition") != DEFINITION:
        raise DefinitionError(f"{PLATFORM_FILE}: definition must be {DEFINITION}")
    owner = {name: {} for name in SLOTS}
    items = {name: {} for name in SLOTS}
    for group, definition in sorted(definitions.items()):
        if definition.get("definition") != DEFINITION or definition.get("group") != group:
            raise DefinitionError(f"{group}{SUFFIX}: definition must be {DEFINITION} and group {group}")
        unknown = set(definition) - {"definition", "group", "$schema", *SECTIONS, *READ_IN_PLACE}
        if unknown:
            raise DefinitionError(f"{group}{SUFFIX}: unknown sections {sorted(unknown)}")
        own_checks(group, definition)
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
        order = platform.get("order", {}).get(name, []) if ordered else []
        stale = sorted(set(order) - set(items[name]))
        if stale:
            raise DefinitionError(f"{PLATFORM_FILE}: order.{name} lists {stale}, which no definition holds; remove them")
        ids = [*order, *sorted(set(items[name]) - set(order))]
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
    if set(naming["renames"]["tables"]) & set(naming["renames"]["not_recreated"]):
        raise DefinitionError(f"{NAMING}: a table is both renamed and not recreated")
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
    ("platforms/foundation-platform/crates/lakehouse/lakehouse-domain/src/lakehouse_registry.rs",
     r'Self::\w+ => "([a-z0-9-]+-(?:prod|dev))"'),
    ("platforms/foundation-platform/config/lakekeeper-prod.contract.json", r'"bucket": "([^"]+)"'),
    ("platforms/foundation-platform/config/lakekeeper-canary.contract.json", r'"bucket": "([^"]+)"'),
    (AWS, r'"state_bucket": "([^"]+)"'),
    ("platforms/foundation-platform/.env.example", r"(?m)^FOUNDATION_PLATFORM_R2_\w+_BUCKET=(\S+)"),
    ("platforms/foundation-platform/.env.local.example", r"(?m)^FOUNDATION_PLATFORM_R2_\w+_BUCKET=(\S+)"),
    ("products/gongzzang/contracts/platform-integration/lakehouse-registry-policy.v1.json",
     r'"bucket_name": "([^"]+)"'),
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
    for contract, path in (("datasets/sources/data-go-kr-onbid/data-go-kr-onbid.contract.json", ("media", "object_prefix")),
                           ("datasets/sources/courtauction-go-kr/courtauction-go-kr.contract.json", ("sale_specifications", "object_prefix"))):
        consumers[f"{contract} {'.'.join(path)}"] = at(read_json(root / "platforms/foundation-platform" / contract), path) + "/"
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
    pending = set(naming["renames"]["tables"]) | set(naming["renames"]["not_recreated"])
    for node in documents[GRAPH]["nodes"]:
        table = node.get("table_name")
        if table and table not in pending and table.split(".", 1)[0] not in naming["namespaces"]:
            problems.append(f"{GRAPH}: {node['id']}: table {table} is outside the namespaces {naming['namespaces']} "
                            "and not on the rename work list")
    return problems


def own_checks(group, definition):
    """A group checks only its own assets, once per check name each (one definition
    owns one fact). A check on another group's node, or the same check twice, is refused."""
    assets = {node["id"] for node in definition.get("assets", [])}
    seen = set()
    for check in definition.get("asset_checks", []):
        if check.get("asset") not in assets:
            raise DefinitionError(f"{group}{SUFFIX}: asset check {check.get('check')} is on {check.get('asset')}, "
                                  "not an asset of this group; the asset's own definition holds its checks")
        if (check["asset"], check.get("check")) in seen:
            raise DefinitionError(f"{group}{SUFFIX}: asset check {check.get('check')} is listed twice on {check['asset']}")
        seen.add((check["asset"], check.get("check")))


def lane_index(documents):
    """Every by-PNU lane and what serves it, read from the definitions once (inventory B-F02).

    The parcel and building lanes and every `by_pnu_lanes` line. Each lane's serving nodes are its
    `<lane>-by-pnu-section-packs` and `<lane>-by-pnu-serving` graph nodes; its Gold tables are the
    Gold nodes with an edge into them; its bake and rebuild jobs are the jobs that carry an edge into
    the serving nodes and into the Gold nodes. No name is derived from another by a spelling rule but
    the environment prefix, which the publisher reads (FOUNDATION_PLATFORM_<LANE>_BY_PNU_SERVING); a
    reader takes all of it from here instead of re-deriving it.
    """
    r2, graph, jobs = documents[R2], documents[GRAPH], all_jobs(documents)
    kinds = r2.get("by_pnu_lanes", {})
    nodes = {node["id"]: node for node in graph["nodes"]}
    edges = {edge["id"]: edge for edge in graph["edges"]}

    def writers(node_ids):
        return [job for job in jobs if any(edges[e]["to"] in node_ids for e in job["pipeline_graph_edges"] if e in edges)]

    lanes = []
    for lane in ("parcel", "building", *kinds):
        serving = [n for n in (f"{lane}-by-pnu-section-packs", f"{lane}-by-pnu-serving") if n in nodes]
        # The tables it bakes: what feeds its serving nodes. A table its bake only checks against (the unit price
        # lane reads the building Gold the building lane serves, relation validates) is not one.
        gold = sorted({edges[e]["from"] for e in edges if edges[e]["to"] in serving and edges[e]["relation"] == "feeds"
                       and nodes[edges[e]["from"]]["type"] == "gold_table"})
        line = kinds.get(lane, {})
        lanes.append({
            "lane": lane,
            # Where the lane's gateway block is: the host lanes' own key, a kind's host, or a lane line
            # that holds its own block (unit-price).
            "gateway_block": (f"{lane}_by_pnu_gateway" if lane in ("parcel", "building")
                              else line["host"] if "host" in line else f"by_pnu_lanes.{lane}"),
            "kind": line.get("kind"),
            "section": line.get("section"),
            "env_prefix": "FOUNDATION_PLATFORM_" + lane.upper().replace("-", "_") + "_BY_PNU_SERVING",
            "serving_nodes": serving,
            "gold_tables": [nodes[n]["table_name"] for n in gold],
            "bake_jobs": [{"id": job["id"]} for job in writers(set(serving))],
            "rebuild_jobs": [{"id": job["id"]} for job in writers(set(gold))],
        })
    # The map's tile layers, the other half of what users see: each `tiles` surface's
    # publication unit (its key in the runtime manifest) and the table whose snapshot a release names.
    tile_units = [{
        "unit": node["publication_unit"]["key"],
        "serving_node": node["id"],
        "snapshot_table": node["publication_unit"]["snapshot_table"],
        "bake_jobs": [{"id": job["id"]} for job in writers({node["id"]})],
    } for node in graph["nodes"] if node.get("surface_kind") == "tiles"]
    return {"schema_version": LANE_INDEX_SCHEMA,
            "generated_by": "scripts/catalog/declared_definitions.py; never edited, never committed",
            "lanes": lanes,
            "tile_units": tile_units}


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
# What a writer's contract step reads besides its own tables (data-quality-check.py CODE_CHANGE_TABLE and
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


def lakekeeper_declaration(documents, aws):
    """What the Lakekeeper catalog holds, from the graph: never a hand list.

    - tables: the table nodes whose definition says `catalog: lakekeeper` (their component has switched);
    - lanes: per AWS lane (config/aws-platform.contract.json collect.lanes, its job's id), `select` on every
      such table one of its job's edges starts from, `write` on every such table its edges feed when the job
      is a table writer (dagster_group silver or gold): `write` names the table's load, one lane a table; and
      `pin` on every such table it bakes into a by-PNU lane's serving nodes (`lane_index`) when it commits: a bake
      pins the snapshot it serves with a tag, a tag is a table commit, and the
      reconciler grants a pin as Lakekeeper's `write` (2026-12-10, W129: six bakes holding select alone were
      refused 403 on their pin); a lane with neither holds no client;
    - services: per always-on service that reads the catalog, `select` on the tables its contracts name
      (`service_grants`);
    - ledger_sources: per lane with a grant, the Bronze sources it writes (its `bronze/source=<id>/` write
      prefixes) and, for a lane that writes a table, the ones it reads (its read prefixes: its load plans from
      their ledger rows, whether or not their collector holds a grant), whose host ledger rows move
      to the AWS ledger with it; and per lane that states `state: ledger` (what it has
      done is the Bronze ledger) and runs (not paused), its
      write and read prefixes' sources, with or without a grant: it decides what Bronze holds from those rows, so
      they move in the release that turns its host writer off (the export refuses a source whose host writer still
      runs; W123g, coordinator 2026-12-03 (c)).
    """
    graph, jobs = documents[GRAPH], all_jobs(documents)
    nodes = {node["id"]: node for node in graph["nodes"]}
    edges = {edge["id"]: edge for edge in graph["edges"]}
    marked = [node for node in nodes.values() if node.get("catalog") == CATALOG_LAKEKEEPER]
    for node in marked:
        if node["type"] not in ("silver_table", "gold_table") or not node.get("table_name"):
            raise DefinitionError(f"{node['id']}: only a Silver or Gold table lives in the Lakekeeper catalog")
    held = {node["id"]: node["table_name"] for node in marked}
    lanes_of = (aws.get("collect") or {}).get("lanes") or {}
    baked = {node for lane in lane_index(documents)["lanes"] for node in lane["serving_nodes"]}
    lanes, ledger = {}, {}
    for job in jobs:
        carried = carried_edges(job, edges)
        writer = job.get("dagster_group") in TABLE_WRITER_GROUPS and not reads_only(job)
        grants = {
            "select": sorted({held[e["from"]] for e in carried if e["from"] in held}),
            "write": sorted({held[e["to"]] for e in carried if e["to"] in held and e["relation"] == "feeds" and writer}),
            "pin": sorted({held[e["from"]] for e in carried
                           if e["from"] in held and e["to"] in baked and e["relation"] == "feeds" and not reads_only(job)}),
        }
        if grants["write"]:
            grants["select"] = sorted({*grants["select"], *(t for t in CHECK_READS if t in held.values())})
        grants = {privilege: tables for privilege, tables in grants.items() if tables}
        lane = lanes_of.get(job["id"])
        ledger_lane = lane is not None and lane.get("state") == "ledger" and not lane.get("paused")
        if lane is None or not (grants or ledger_lane):
            continue
        if grants:
            lanes[job["id"]] = grants
        prefixes = list(lane.get("write_prefixes", []))
        if "write" in grants or ledger_lane:
            prefixes += lane.get("read_prefixes") or []
        ledger[job["id"]] = sorted({prefix.removeprefix("bronze/source=").rstrip("/")
                                    for prefix in prefixes if prefix.startswith("bronze/source=")})
    # A versioned table's current table is written by the commit that appends the table, in the same
    # lane, and read by every lane that reads the table (its current rows, wherever it stands at the reader's pin): the
    # contract artifact names it, and it is held and granted with its table, never listed by hand.
    current_of = current_tables(held.values())
    for grants in lanes.values():
        for privilege in ("select", "write"):
            if grants.get(privilege):
                grants[privilege] = sorted({*grants[privilege], *(current_of[t] for t in grants[privilege] if t in current_of)})
    held = {**held, **{f"{node}{CURRENT_SUFFIX}": current_of[table] for node, table in list(held.items()) if table in current_of}}
    written = {table for grants in lanes.values() for table in grants.get("write", [])}
    unwritten = sorted(set(held.values()) - written)
    if unwritten:
        raise DefinitionError(f"{unwritten}: a table of the Lakekeeper catalog that no AWS lane writes; its load "
                              "moves with it (a lane in config/aws-platform.contract.json)")
    return {"schema_version": LAKEKEEPER_SCHEMA,
            "generated_by": "scripts/catalog/declared_definitions.py; never edited, never committed",
            "tables": sorted(held.values()),
            "lanes": lanes,
            "services": service_grants(aws, set(held.values()), current_of),
            "ledger_sources": {lane: sources for lane, sources in ledger.items() if sources}}


def service_grants(aws, held, current_of, platform_root=None):
    """{principal: {"select": [table]}} of the platform's always-on services that read the catalog: every block of
    config/aws-platform.contract.json with a `catalog_principal` and `reads` (the domain-1 data API data_api;
    the domain-2 listing API listing_api). A service's tables are
    the values its contracts name (`reads`: {contract file: [dotted field path]}), so the grant follows the code's own
    declaration and is never a hand list; a versioned table's current table comes with it. Select only:
    no service writes a table. Refuses a table the catalog does not hold (the service could not read it) and a field
    its contract lacks."""
    platform_root = platform_root or ROOT / "platforms" / "foundation-platform"
    grants = {}
    for name, service in sorted(aws.items()):
        if not (isinstance(service, dict) and "catalog_principal" in service and "reads" in service):
            continue
        tables = set()
        for relative, fields in sorted(service["reads"].items()):
            contract = json.loads((platform_root / relative).read_text(encoding="utf-8"))
            for field in fields:
                value = contract
                for part in field.split("."):
                    if not isinstance(value, dict) or part not in value:
                        raise DefinitionError(f"{name}.reads: {relative} has no {field}")
                    value = value[part]
                tables.add(value)
        unheld = sorted(tables - held)
        if unheld:
            raise DefinitionError(f"{unheld}: {name} reads a table the Lakekeeper catalog does not hold "
                                  f"(config/aws-platform.contract.json {name}.reads)")
        tables |= {current_of[table] for table in tables if table in current_of}
        grants[service["catalog_principal"]] = {"select": sorted(tables)}
    return grants


def job_tables(documents):
    """Per job, the lakehouse tables its running edges name (both ends that are tables, `carried_edges`): the one list
    its run may touch. A read only its code named (W109f found 124: the place-identity inputs, the 시군구 crosswalk's code
    change table, the land lanes' 시도 list) becomes an edge, or the run that makes it fails."""
    graph, jobs = documents[GRAPH], all_jobs(documents)
    tables = {node["id"]: node["table_name"] for node in graph["nodes"] if node.get("table_name")}
    edges = {edge["id"]: edge for edge in graph["edges"]}

    def ends(job, edge):
        return (edge["from"],) if reads_only(job) else (edge["from"], edge["to"])

    # A job that writes a versioned table also writes its current table, and a job that reads one reads its current
    # table: the commit keeps both, and a reader reads the current rows there.
    current_of = current_tables(tables.values())

    def touched(job):
        named = {tables[end] for edge in carried_edges(job, edges) for end in ends(job, edge) if end in tables}
        if writes_tables(job, edges, tables):
            named |= set(CHECK_READS) & set(tables.values())
        return sorted(named | {current_of[table] for table in named if table in current_of})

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
    return {
        # The API example is the graph itself (render-pipeline-map.py `EXAMPLE`).
        EXAMPLE: dump(documents[GRAPH]),
        MAP: pipeline_map.render(documents[GRAPH], read_json(root / ENDPOINTS)),
        LANE_INDEX: dump(lane_index(documents)),
        LAKEKEEPER: dump(lakekeeper_declaration(documents, aws)),
        JOB_TABLES: dump(job_tables(documents)),
        PLATFORM_HOSTS: dump(hosts),
        PUBLIC_SERVICES: dump(public_services(hosts, read_json(root / DEPLOYS), aws)),
        LISTING_FILTERS: dump(listing_filters(read_json(root / LISTING), read_json(root / FILTER_CATALOG),
                                              root / "platforms" / "foundation-platform")),
        LISTING_REPORT_WEB: dump(listing_report(read_json(root / LISTING))),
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


def sido_lanes(aws, jobs):
    """The lanes one run request starts once a 시도 (SIDO_LANES_CONSOLE), and how many 시도 that is. The rule is the code
    location's (sido_partitions.partitioned); its test holds this list to the lanes it partitions."""
    lanes = aws["collect"]["lanes"]
    return {"$comment": "Generated by scripts/catalog/declared_definitions.py from the AWS contract and the job list; never edit.",
            "runs": len(aws["collect"]["sido_partitions"]["codes"]),
            "lanes": sorted(job["id"] for job in jobs.get("aws_jobs", []) if job.get("commits") == "as_it_goes"
                            and lanes[job["id"]]["command"] == "run-gold-versions")}


def listing_filters(contract, catalog, platform_root):
    """The listing filters (LISTING_FILTERS): the listing contract's, in its order (each property with x-listing.filter,
    its op, its value type, its values (its enum or its $defs entry's, null left out; a boolean's two) and its
    slider), then the filter catalog's place attributes, in its order (its x-filter op, its values: a boolean's two,
    or the codes of the contract its x-filter.values names with their names as labels, and its slider). A name in
    both is refused: each filter has one owner."""
    filters = []
    for name, schema in contract["properties"].items():
        rule = schema.get("x-listing", {}).get("filter")
        if rule is None:
            continue
        if "$ref" in schema:
            schema = {**contract["$defs"][schema["$ref"].removeprefix("#/$defs/")], **schema}
        types = schema.get("type", "string" if "enum" in schema else None)
        kind = next(t for t in ([types] if isinstance(types, str) else types) if t != "null")
        values = [True, False] if kind == "boolean" else [v for v in schema.get("enum", []) if v is not None]
        filters.append({"name": name, "op": rule["op"], "type": kind, "description": schema["description"],
                        **({"values": values} if values else {}),
                        **({"slider": rule["slider"]} if "slider" in rule else {})})
    for name, schema in catalog["places"]["properties"].items():
        if any(existing["name"] == name for existing in filters):
            raise DefinitionError(f"{name} is both a listing filter ({LISTING}) and a place attribute "
                                  f"({FILTER_CATALOG})")
        rule = schema["x-filter"]
        values, labels = ([True, False], {}) if schema["type"] == "boolean" else ([], {})
        if "values" in rule:
            listed = json.loads((platform_root / rule["values"]).read_text(encoding="utf-8"))["categories"]
            values, labels = [entry["code"] for entry in listed], {entry["code"]: entry["name"] for entry in listed}
        filters.append({"name": name, "op": rule["op"], "type": schema["type"], "description": schema["description"],
                        **({"values": values} if values else {}), **({"labels": labels} if labels else {}),
                        **({"slider": rule["slider"]} if "slider" in rule else {})})
    return {"$comment": f"Generated by scripts/catalog/declared_definitions.py from {LISTING} (x-listing.filter) and "
                        f"{FILTER_CATALOG} (places); never edit.", "filters": filters}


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


def write_definitions(directory, platform, definitions):
    directory.mkdir(parents=True, exist_ok=True)
    (directory / PLATFORM_FILE).write_text(dump(platform), encoding="utf-8", newline="\n")
    for group, definition in definitions.items():
        (directory / f"{group}{SUFFIX}").write_text(
            dump({"$schema": SCHEMA, **definition}), encoding="utf-8", newline="\n")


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


def read_definitions(root):
    """The platform file and every group's definition under `root`: the definition files, then one per HUB family
    lane (`family_definitions`) from the family files of the same tree."""
    platform = read_json(root / JOB_DEFINITIONS / PLATFORM_FILE)
    definitions = {}
    for group, path in definition_files(root).items():
        definition = read_json(path)
        definition.pop("$schema", None)
        definitions[group] = definition
    for group, definition in family_definitions(root / FAMILY_CONTRACTS).items():
        if group in definitions:
            raise DefinitionError(f"{group}{SUFFIX}: a HUB family lane's definition is derived from its family "
                                  "file entry; remove the file")
        definitions[group] = definition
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

def family_definitions(contracts):
    """group -> the definitions the HUB family files make.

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
            edges.append(f"source-building-hub-bulk-to-silver-{lane}")
            edges.append(f"silver-legal-dong-code-change-to-silver-{lane}")
            edges.extend(f"{crosswalk_input}-to-silver-{lane}" for crosswalk_input in CROSSWALK_INPUTS)
            estimates.append(entry["first_run"]["estimate_seconds"])
            definitions[f"silver-{lane}"] = {
                "definition": DEFINITION,
                "group": f"silver-{lane}",
                "assets": [{
                    "id": f"silver-{lane}",
                    "type": "silver_table",
                    "title": entry["title"],
                    "description": entry["description"],
                    "status": "contract_only",
                    "owner": "foundation-platform",
                    "evidence_refs": [f"{FAMILY_CONTRACTS}/{path.name}", family["decision"]],
                    # B2 of the Basin move: the family's tables and its run on AWS.
                    "catalog": CATALOG_LAKEKEEPER,
                }],
                "dependencies": [{
                    "from": "source-building-hub-bulk",
                    "to": f"silver-{lane}",
                    "relation": "feeds",
                    "status": "partial",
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
                    "to": f"silver-{lane}",
                    "relation": "feeds",
                    # As the lane's source edge: its table is a contract until the family run lands it.
                    "status": "partial",
                    "via": ["platforms/foundation-platform/crates/publisher/foundation-publisher-silver/src/sigungu_crosswalk.rs"],
                    "description": ("The export composes each PNU through the 시군구 crosswalk of "
                                    "silver.legal_dong_code_change, proven against its history since the "
                                    "build."),
                }, *crosswalk_reads(f"silver-{lane}", "partial")],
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
        lanes[block["lane"]] = (slugs, [document["handoff_prefix"]] if document.get("handoff_prefix") else [])
    family = [f"hubgokr__{lane.replace('-', '_')}" for path in sorted(contracts.glob(FAMILY_GLOB)) for lane in read_json(path)["lanes"]]
    lanes[FAMILY_LANE] = (family, [f"work/{slug}" for slug in family])
    return lanes


def aws_contract(root):
    """config/aws-platform.contract.json with each Silver refresh lane's prefixes, which the lane does not state
    (COLLECT_PREFIXES); {} where the tree has none (a test's)."""
    if not (root / AWS).is_file():
        return {}
    aws = read_json(root / AWS)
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


def committed(root):
    return {path: read_json(root / path) for path in SOURCE_ARTIFACTS}


GENERATED = (*SOURCE_ARTIFACTS, *PLATFORM_ARTIFACTS, *DERIVED_ARTIFACTS)


def artifacts(root, renderers_root=None):
    """Path -> text of every generated artifact, from the definitions under `root`."""
    documents = generate(*read_definitions(root))
    files = {path: dump(document) for path, document in documents.items()}
    files.update(derived(root, documents, renderers_root))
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
        held = subprocess.run(["git", "-C", str(root), "show", f"{rev}:{CONTRACTS_PATH}"], capture_output=True, check=False)
        if held.returncode == 0:
            (tree / CONTRACTS_PATH).parent.mkdir(parents=True, exist_ok=True)
            (tree / CONTRACTS_PATH).write_bytes(held.stdout)
        documents = generate(*read_definitions(tree))
        if path in documents:
            return dump(documents[path])
        (tree / ENDPOINTS).parent.mkdir(parents=True, exist_ok=True)
        (tree / ENDPOINTS).write_bytes(_git(root, "show", f"{rev}:{ENDPOINTS}"))
        # Every contract of the platform's config the derived artifacts read (aws, the front door, the listing, the
        # Worker deploys, the filters, the land categories, ...), as that commit holds them.
        config = pathlib.PurePosixPath(AWS).parent.as_posix()
        (tree / config).mkdir(parents=True, exist_ok=True)
        for name, data in _files(root, rev, config, "*.json").items():
            (tree / config / name).write_bytes(data)
        return derived(tree, documents, renderers_root=root)[path]


def measure(root):
    platform, definitions = read_definitions(root)
    documents = generate(platform, definitions)
    lanes = sorted(at(documents[R2], ("by_pnu_lanes",)))
    return {
        "definitions": len(definitions),
        "items": {name: len(at(documents[SLOTS[name][0]], SLOTS[name][1])) for name in SLOTS},
        "by_pnu_lanes": len(lanes),
        # The definition files a lane's facts are in: one, so one edit adds a lane.
        "files_one_lane_touches": {lane: sum(1 for d in definitions.values() if lane in d.get("by_pnu_lanes", {}))
                                   for lane in lanes},
    }


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("command", choices=("generate", "check", "show", "split", "measure"))
    parser.add_argument("--root", type=pathlib.Path, default=ROOT)
    parser.add_argument("--out", type=pathlib.Path, help="generate: write under this root instead of --root")
    parser.add_argument("--renderers-root", type=pathlib.Path,
                        help="generate: run the renderers of this tree (the host's control checkout)")
    parser.add_argument("--rev", help="show: the commit")
    parser.add_argument("--path", help="show: the generated artifact")
    parser.add_argument("--definitions", type=pathlib.Path, help="split: write here")
    args = parser.parse_args(argv)
    root = args.root.resolve()
    try:
        if args.command == "generate":
            renderers = args.renderers_root.resolve() if args.renderers_root else None
            write_artifacts((args.out or root).resolve(), artifacts(root, renderers))
            return 0
        if args.command == "check":
            problems = check(root)
            for problem in problems:
                print(f"FAIL declared-definitions: {problem}", file=sys.stderr)
            return 1 if problems else 0
        if args.command == "show":
            if not args.rev or args.path not in GENERATED:
                parser.error(f"show needs --rev and --path, one of {GENERATED}")
            sys.stdout.buffer.write(show(root, args.rev, args.path).encode("utf-8"))
            return 0
        if args.command == "measure":
            print(json.dumps(measure(root), ensure_ascii=False, indent=2))
            return 0
        if args.definitions is None:
            parser.error("split needs --definitions")
        write_definitions(args.definitions, *split(committed(root)))
        return 0
    except DefinitionError as error:
        print(f"FAIL declared-definitions: {error}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
