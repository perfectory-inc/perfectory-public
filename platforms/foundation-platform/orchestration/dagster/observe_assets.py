"""Dagster's assets, generated from the two files Airflow's DAGs come from (root ADR-0333 §2, stage 0).

Nothing here is written by hand: every pipeline-graph node (docs/catalog/pipeline-graph.v1.json) is
an asset, its edges are the asset's deps, its declared definition (definitions/<group>.definition.json,
root ADR-0415) is its asset group, and the jobs in orchestration/jobs.v1.json that write it are mapped
to it through dagster-airlift. The two files are generated from the definitions (root ADR-0418), so
every asset, dep, group and mapping comes from one place. The mapping is the task that records the job's output
asset events (`job_specs.PUBLISH_TASK_ID`): Airflow records them exactly when that task succeeds, so
Dagster's materialization is the same fact as Airflow's asset event, read from the same job spec
(`job_specs.load_specs`, which foundation_jobs.py builds the DAGs from). The two orchestrators
cannot drift: a job or edge changes both or neither.

In this stage Dagster only observes (airlift's "observe" step): Airflow runs every job. Each asset a
job writes carries that job's code version (job_code_version.py, root ADR-0499), so Dagster shows a
release that changed what writes it, and AutomationCondition.code_version_changed() reads the same
version on the day the job moves here; the asset reconciler starts a failed job again on it now.
"""

import hashlib
import json
import pathlib
import sys

from dagster import AssetKey, AssetSpec
from dagster_airlift.core import assets_with_multiple_task_mappings

DAGS = pathlib.Path(__file__).resolve().parents[1] / "dags"
if str(DAGS) not in sys.path:
    sys.path.insert(0, str(DAGS))

import job_code_version  # noqa: E402
import job_specs  # noqa: E402  (beside foundation_jobs.py; it adds infra/datahub to the path)
from dataset_names import name_of, platform_of  # noqa: E402


def asset_key(dataset):
    """The Dagster key of a pipeline-graph dataset: its catalog platform, then its name's dotted parts.

    `iceberg://gold.unit_price` is `iceberg/gold/unit_price`: the identity Airflow's asset and the
    data catalog already use (job_specs.asset_uri), split where the catalog's name is.
    """
    namespace, name = dataset
    return AssetKey([namespace, *name.split(".")])


DEFINITIONS = job_specs.PLATFORM_ROOT / "definitions"
DEFINITION_SUFFIX = ".definition.json"
PLATFORM_DEFINITION = "platform.definition.json"


FAMILY_CONTRACTS = job_specs.PLATFORM_ROOT / "infra" / "lakehouse" / "contracts"
FAMILY_GLOB = "hub-lane-family-*.v1.json"


def declared_definitions():
    """group -> its definition, the files jobs.v1.json and the pipeline graph are generated from.

    A HUB family lane has no file: scripts/catalog/declared_definitions.py derives its definition from
    its family file entry (root ADR-0551). Its group and its one asset are both `silver-<lane>`, which
    is all a group here needs (the family's one job group holds no asset).
    """
    definitions = {path.name[: -len(DEFINITION_SUFFIX)]: json.loads(path.read_text(encoding="utf-8"))
                   for path in sorted(DEFINITIONS.glob(f"*{DEFINITION_SUFFIX}")) if path.name != PLATFORM_DEFINITION}
    for path in sorted(FAMILY_CONTRACTS.glob(FAMILY_GLOB)):
        for lane in json.loads(path.read_text(encoding="utf-8"))["lanes"]:
            definitions[f"silver-{lane}"] = {"assets": [{"id": f"silver-{lane}"}]}
    return definitions


def asset_groups(definitions=None):
    """Pipeline-graph node id -> its Dagster group: the definition that holds it, as Dagster spells a
    group name (letters, digits and underscores)."""
    definitions = declared_definitions() if definitions is None else definitions
    return {node["id"]: group.replace("-", "_")
            for group, definition in definitions.items() for node in definition.get("assets", [])}


def contracts():
    """jobs.v1.json and pipeline-graph.v1.json, as job_specs reads them."""
    return (json.loads(job_specs.JOBS.read_text(encoding="utf-8")),
            json.loads(job_specs.GRAPH.read_text(encoding="utf-8")))


def node_keys(graph):
    """Pipeline-graph node id -> its asset key; two nodes that would share a key are refused."""
    keys = {node["id"]: asset_key((platform_of(node), name_of(node))) for node in graph["nodes"]}
    if len(set(keys.values())) != len(keys):
        raise job_specs.JobListError("two pipeline-graph nodes name the same dataset; Dagster needs one key each")
    return keys


def writers(jobs, graph):
    """Pipeline-graph node id -> the DAG ids whose publish task records its events, in job-list order.

    A job Dagster runs (`proxied`) is not among them: its Dagster run logs its outputs' materializations
    itself (run_jobs.py), and airlift would otherwise add one more for the same run."""
    specs = {spec.job_id: spec for spec in job_specs.load_specs(jobs, graph)}
    found = {}
    for job_id, (_, outputs) in job_specs.job_nodes(jobs, graph).items():
        if specs[job_id].dagster_stage in job_specs.DAGSTER_RUNS:
            continue
        for node_id in outputs:
            found.setdefault(node_id, []).append(specs[job_id].dag_id)
    return found


def _reaches(edges, start, goal):
    seen, todo = set(), [start]
    while todo:
        node = todo.pop()
        if node == goal:
            return True
        if node not in seen:
            seen.add(node)
            todo.extend(edge["to"] for edge in edges if edge["from"] == node)
    return False


# The relations whose edge closes a loop without being a dependency (feedback_edges).
FEEDBACK_RELATIONS = ("schedules", "anchors", "validates")


def feedback_edges(graph):
    """The edges by which a dataset feeds back what it is made from: a serving surface's staff
    decisions coming back (the lineage stewardship loop, root ADR-0118 §2), a `schedules` edge by
    which a collector reads its own ledger to plan its next run (the court auction 물건상세 frontier,
    root ADR-0352, ADR-0384) — scheduling state, not data — and an `anchors` edge by which a load reads
    a table only at a snapshot an earlier step recorded, never its head (the map-edit ledger pinning each
    edit to the served build it was made over, root ADR-0621 §3; its lane's `pinned_reads`, W135) — the
    table's past, not its change — and a `validates` edge by which a load's check reads a table to judge what
    the load wrote, never to make it (the region rule reading the 법정동 code tables that the boundaries feed,
    root ADR-0624 2026-12-10 addendum; the AWS lanes' collect_lane.check_reads) — the check's input, not
    the data's. An asset graph has no cycles, so these are
    the asset's metadata, not its deps; any other cycle is refused, so a new one is a decision, not a
    hang (dagster-airlift walks deps recursively and never returns on a cycle)."""
    types = {node["id"]: node["type"] for node in graph["nodes"]}
    feedback = {edge["id"] for edge in graph["edges"]
                if (types[edge["from"]].startswith("serving") or edge.get("relation") in FEEDBACK_RELATIONS)
                and _reaches(graph["edges"], edge["to"], edge["from"])}
    rest = [edge for edge in graph["edges"] if edge["id"] not in feedback]
    looping = sorted(edge["id"] for edge in rest if _reaches(rest, edge["to"], edge["from"]))
    if looping:
        raise job_specs.JobListError(f"pipeline-graph edges form a cycle that no serving surface closes: {looping}")
    return feedback


def code_versions(jobs, graph, version_of=job_code_version.version):
    """Pipeline-graph node id -> the code version of what writes it: its writer's, or for a node several
    jobs write, the digest of their ids and versions."""
    listing = {job["id"]: job for job in jobs["jobs"]}
    written: dict[str, list] = {}
    for job_id, (_, outputs) in job_specs.job_nodes(jobs, graph).items():
        for node_id in outputs:
            written.setdefault(node_id, []).append(job_id)
    versions = {}
    for job_id in sorted({j for ids in written.values() for j in ids}):
        try:
            versions[job_id] = version_of(listing[job_id])
        except (OSError, ValueError, KeyError):
            continue  # no version is shown rather than no code location: the job list's own checks refuse it
    found = {}
    for node_id, ids in written.items():
        if any(job_id not in versions for job_id in ids):
            continue
        parts = sorted((job_id, versions[job_id]) for job_id in ids)
        found[node_id] = parts[0][1] if len(parts) == 1 else hashlib.sha256(json.dumps(parts).encode()).hexdigest()
    return found


def observed_assets(jobs=None, graph=None, definitions=None, version_of=job_code_version.version):
    """One AssetSpec per pipeline-graph node; the nodes a job writes are mapped to its publish task and
    carry its code version."""
    if jobs is None or graph is None:
        jobs, graph = contracts()
    keys = node_keys(graph)
    groups = asset_groups(definitions)
    feedback = feedback_edges(graph)
    deps, fed_back = {}, {}
    for edge in graph["edges"]:
        (fed_back if edge["id"] in feedback else deps).setdefault(edge["to"], set()).add(edge["from"])
    written = writers(jobs, graph)
    versions = code_versions(jobs, graph, version_of)
    assets = []
    for node in graph["nodes"]:
        dataset = (platform_of(node), name_of(node))
        spec = AssetSpec(
            keys[node["id"]],
            deps=[keys[source] for source in sorted(deps.get(node["id"], ()))],
            description=node.get("title"),
            group_name=groups[node["id"]],
            code_version=versions.get(node["id"]),
            kinds={dataset[0]},
            metadata={"pipeline_graph_node": node["id"], "node_type": node["type"],
                      "dataset": job_specs.asset_uri(dataset),
                      **({"fed_back_by": sorted(fed_back[node["id"]])} if node["id"] in fed_back else {})},
        )
        if node["id"] in written:
            assets.extend(assets_with_multiple_task_mappings(
                assets=[spec],
                task_handles=[{"dag_id": dag_id, "task_id": job_specs.PUBLISH_TASK_ID} for dag_id in written[node["id"]]],
            ))
        else:
            assets.append(spec)
    return assets


def dag_ids(jobs=None, graph=None):
    """The DAGs Dagster reads: one per job, as foundation_jobs.py names them."""
    if jobs is None or graph is None:
        jobs, graph = contracts()
    return {spec.dag_id for spec in job_specs.load_specs(jobs, graph)}
