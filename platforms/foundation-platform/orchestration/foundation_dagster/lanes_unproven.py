"""prod-check lanes-unproven (a lane never ran, its sensor stopped by default, and nobody saw it until the data API that
reads it was raised): each lane of the contract that has never succeeded (no asset of its job was built, or Dagster holds
no asset of it) or whose sensors that start it (starting) are not all running, with their states and code defaults (dagster.automation.paused sets every default
of a lane while it holds), then the lists of both. It reads; no arguments. Its own module because prod_check.py
is at the file line limit; prod_check hands it its asset and instigator readers."""

from foundation_dagster import collect_lane

# Each lane's newest materializations: the one query lanes-unproven reads.
QUERY = """query Lanes {
  assetNodes { assetKey { path } jobNames
    assetMaterializations(limit: 10) { metadataEntries { label ... on TextMetadataEntry { text } } } }
}"""
# The sensors of its own a lane may have, by the names lanes.py and tile_lane.py give them.
LANE_SENSORS = ("_automation", "_files_automation", "_inputs")


def starting(lane, entry, sensors):
    """The sensors that start `lane`: its own, and the one every lane without its own `_automation` shares (starts.py); a lane
    a person alone starts has none."""
    own = [lane + suffix for suffix in LANE_SENSORS if lane + suffix in sensors]
    if lane + LANE_SENSORS[0] in own or entry.get("started_by") == "hand":
        return own
    shared = "platform_automation" if entry.get("management") else (
        "data_automation" if collect_lane.started_by_inputs(entry) else "collect_automation")
    return [*own, shared]


def rows(context, asset_nodes, webserver, runnable_instigators, has_built):
    url = webserver(context)
    lanes = context.contract["collect"]["lanes"]
    assets, done = {}, set()
    for node in asset_nodes(context, QUERY, url):
        for job in node.get("jobNames") or []:
            lane = job.removesuffix("_job")
            if job.endswith("_job") and lane in lanes:
                assets[lane] = assets.get(lane, 0) + 1
                if any(map(has_built, node.get("assetMaterializations") or [])):
                    done.add(lane)
    sensors = {name: (status, default) for kind, name, _, _, status, default in runnable_instigators(context, url)
               if kind == "sensor"}
    unproven, stopped = [], []
    for lane in sorted(lanes):
        its = {name: sensors[name] for name in starting(lane, lanes[lane], sensors) if name in sensors}
        idle = sorted(name for name, (status, _) in its.items() if status != "RUNNING")
        if lane in done and not idle:
            continue
        if lane not in done:
            unproven.append(lane)
        if idle:
            stopped.append(lane)
        yield {"lane": lane, "assets": assets.get(lane, 0), "succeeded": lane in done,
               "sensors": {name: {"status": status, "default": default} for name, (status, default) in sorted(its.items())}}
    yield {"lanes": len(lanes), "unproven": unproven, "stopped": stopped}
