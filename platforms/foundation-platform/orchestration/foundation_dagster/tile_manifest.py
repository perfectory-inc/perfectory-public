"""The tile edge's runtime manifest as one asset, `tiles/manifest`.

Catalog is the source and the edge's file its derived copy. The asset is below every step that moves a unit's active
release (each tile lane's `release` and `address`, tile_lane.py) and is the file's one writer (`run-tile-step`'s
`manifest`, tile_assets.rs): the whole manifest, every unit's, so one run repairs any unit. The steps that move a release
never write it, so none can forget to (2026-12-22 `address` did, and the map lost its tiles).

- A lane's release and address jobs hold it, so a run started by hand ends with it whatever the automation's state; any
  tile lane's run may write it (infra/aws collect.tf gives every one the two objects).
- After an automated release its own sensor starts it, with the tags of WRITER's lane; so does its own job.
- The write is short and holds the writer's lock, so it runs in the run's own task.
- Its blocking check `served` reads the public address as the map does (tile_edge.py): the generation written is out,
  every unit is named at an address the contract serves, and each one's proof tile answers 200.
"""

import json
import time

from dagster import (AssetCheckResult, AssetCheckSeverity, AssetCheckSpec, AutomationCondition,
                     AutomationConditionSensorDefinition, Definitions, MaterializeResult, asset, define_asset_job)

from foundation_dagster import collect_lane, instigators, tile_edge, tile_lane

STEP = "manifest"
KEY = tile_lane.MANIFEST_KEY
SERVED = "served"
# What the step prints the manifest it wrote on (tile_assets.rs).
LINE = "tile-manifest-json "
# The public manifest is no-cache: a minute is for the edge's own copy of the object before it.
TRIES, WAIT_SECONDS = 12, 5


def served(generation, read, sleep=time.sleep):
    """What is wrong with the public manifest and its tiles once `generation` was written ([]: nothing). A later
    generation is a later write of the same lock's, Catalog's active one too. `read(url)` -> (status, body)."""
    gateway = json.loads(tile_edge.CONNECTIONS.read_text(encoding="utf-8"))[tile_edge.GATEWAY]
    url = f"https://{gateway['public_hostname']}{gateway['runtime_manifest']['path']}"
    for attempt in range(TRIES):
        status, body = read(url)
        manifest = tile_edge.document(body) if status == 200 else None
        found = manifest.get("manifest_generation") if isinstance(manifest, dict) else None
        if found is not None and found >= generation:
            break
        if attempt + 1 < TRIES:
            sleep(WAIT_SECONDS)
    else:
        return [f"{url} answered {status} at generation {found}; Catalog's is {generation}"]
    urls, failures = tile_edge.tiles(gateway, manifest)
    for unit, tile in urls.items():
        status, body = read(tile)
        if status != 200 or not body:
            failures.append(f"unit {unit}: {tile} answered {status} with {len(body)} bytes")
    return failures


def read_as_a_visitor(url):
    connections = json.loads(tile_edge.CONNECTIONS.read_text(encoding="utf-8"))
    return tile_edge.get(url, connections["by_pnu_section_packs"]["edge_probe"]["user_agent"])


def definitions(lanes, platform, job_list):
    """The asset, its automation sensor and its job, or nothing where no tile lane is."""
    tiles = tile_lane.tile_lanes(lanes)
    if not tiles:
        return Definitions()
    writer = sorted(tiles)[0]

    @asset(key=KEY, group_name=tile_lane.GROUP, kinds={"json"},
           deps=[tile_lane.key(lane, part) for lane in tiles.values() for part in (tile_lane.RELEASE, tile_lane.ADDRESS)],
           # One unit moved is enough: a lane that never released or readdressed holds no other back.
           automation_condition=AutomationCondition.eager().without(~AutomationCondition.any_deps_missing()),
           check_specs=[AssetCheckSpec(SERVED, asset=KEY, blocking=True, description=(
               "The public manifest is the generation written, every unit's tiles are named at an address the contract "
               "serves, and each unit's proof tile answers 200."))],
           description="The runtime manifest the map reads first, written from Catalog's active one.")
    def manifest(context):
        job_id = context.run.tags.get(collect_lane.LANE_TAG)
        if job_id not in tiles:
            raise collect_lane.deterministic_failure(context, f"the run is of {job_id!r}, not of a tile lane")
        report, facts = tile_lane.run_here(context, job_id, tiles[job_id], platform, STEP, LINE)
        summary = report.summary or {}
        if not isinstance(summary.get("generation"), int):
            raise collect_lane.deterministic_failure(context, "the manifest step reported no generation")
        failures = served(summary["generation"], read_as_a_visitor)
        return MaterializeResult(metadata={**summary, **facts}, check_results=[AssetCheckResult(
            check_name=SERVED, passed=not failures, severity=AssetCheckSeverity.ERROR,
            metadata={"failures": failures})])

    tags = collect_lane.run_tags(platform, writer, tiles[writer], job_list)
    sensor = AutomationConditionSensorDefinition(
        "tile_manifest_automation", target=[KEY], run_tags=tags, default_status=instigators.default_status(platform),
        minimum_interval_seconds=platform["dagster"]["automation"]["minimum_interval_seconds"],
        description="Writes the runtime manifest once a unit's active release moved.")
    job = define_asset_job(f"{writer}_{STEP}", selection=[KEY], run_tags=tags,
                           description="Writes the runtime manifest by hand: Catalog's active one, every unit's.")
    return Definitions(assets=[manifest], sensors=[sensor], jobs=[job])
