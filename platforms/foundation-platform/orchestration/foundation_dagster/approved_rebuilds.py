"""The owner's approved rebuilds, each lane once, in the lanes' order (coordinator 2026-12-19: January's run as one
decision, Dagster's own pieces, no step a person takes).

The owner approves the code versions code-changed-lanes lists (contract checks.code_changed.approved). A held lane's
run materializes nothing (lanes.py held), so the run that held already handled its code change (CODE_CHANGED)
and the approval alone would start nothing until an input moved, and then each load would run once for every input
that moved at another time. So one sensor asks for the plan, defined only while an approval names a lane's code version
now (january_preview.plan, the plan the preview prices):

- each approved load, and each load below one (collect_lane.producers), runs once: its run key is the lane and a digest
  of the approvals above it, so Dagster asks once however often a tick sees it, and an approval added later asks again
  only for what lies below it;
- a lane is asked for once every lane of the plan it reads has a successful run of the plan (PLAN_TAG; a run retried
  from its failure keeps it), so it reads every rebuilt input in its one run; a lane cut into 시도 is asked for every
  partition in one run (collect_lane.in_one_run), or for each, and then counts as ended when every partition has;
- a lane whose contract names a collection to have whole first (`after_whole`) also waits until that collector's newest
  run, under the code it has now, read its source to the end (its own `collected` check);
- a lane of several jobs is asked for as its stages, each after the one before (stages): a tile lane's inputs
  observed, every prefix baked, then the merge and the release; a lane by edition's editions listed, each exported,
  then the commit;
- the lane whose run ends in the switch of the edition every door answers from (contract collect.serving_edition_lane) is
  asked for once more when every lane of the plan that builds a part of the edition has ended (SWITCH): its own run ends
  before the last of them, and the waiting tick that would ask again is stopped with the lanes' sensors;
- the run is the lane job's, with its run tags (role, size, the approval's time ceiling: collect_lane.run_tags), as the
  console's requests run (operator_requests.py);
- once the plan's runs have cost contract checks.code_changed.approved_stop_usd, no lane is asked for and the alarm
  topic hears it once; a run under way goes on to its own ceiling, and a raised number resumes the plan.

While approvals are in the contract, this sensor alone starts runs (instigators.default_status: every other one
starts STOPPED), so January is one commit lowering the pause and adding the approvals, and one clearing them once the
plan has ended (its skip reason says so), which gives the lanes back their own sensors.
"""

import hashlib
import json
import time

from dagster import AssetCheckKey, AssetKey, DagsterRunStatus, RunRequest, RunsFilter, SkipReason, sensor
from dagster._core.storage.asset_check_execution_record import AssetCheckExecutionRecordStatus

from foundation_dagster import alerts
from foundation_dagster import collect_lane
from foundation_dagster import instigators
from foundation_dagster import january_preview
from foundation_dagster import sido_partitions
from foundation_dagster import tile_lane

SENSOR = "approved_rebuilds"
PLAN_TAG = collect_lane.PLAN_TAG
PARTITION_TAG = "dagster/partition"
COLLECTED = "collected"  # a collector's check that its run read its source to the end (lanes.py)
SWITCH = "serving_edition_switch"  # the stage of the plan that puts the edition it built in service


def approved(platform, versions):
    """{lane: its approved code version} of each lane whose approval names one of its assets' code versions now."""
    return {lane: entry["version"] for lane, entry in platform["checks"]["code_changed"].get("approved", {}).items()
            if entry["version"] in versions.get(lane, set())}


def keys(approvals, upstream, loads):
    """{lane: its run key} of the plan: the lane and a digest of the approvals of it and the lanes above it."""
    steps, _ = january_preview.plan(set(approvals), upstream, loads, {})
    above = {}

    def ancestors(lane):
        if lane not in above:
            above[lane] = {lane}.union(*(ancestors(source) for source in upstream.get(lane, ()) if source in steps))
        return above[lane]

    return {lane: f"{lane}@" + hashlib.sha256(json.dumps(
                sorted((each, approvals[each]) for each in ancestors(lane) if each in approvals)).encode()).hexdigest()[:16]
            for lane in steps}


def stages(steps, above):
    """The stages of each lane of several jobs (`steps` {lane: its (listing, partitioned, last) jobs}, tile_lane.py and
    edition_lane.py) as the plan asks for them: {lane: [(stage, its job, what it waits for)]}, the first for
    `above(lane)`, the last under the lane's name. The last waits for the listing too: until that ran there is no
    partition to wait for."""
    return {lane: [(listing.name, listing, set(above(lane))), (parted.name, parted, {listing.name}),
                   (lane, last, {listing.name, parted.name})]
            for lane, (listing, parted, last) in steps.items()}


def edition_lanes(platform):
    """The lanes whose runs build the edition every door answers from (config/r2-connections.contract.json serving_edition
    `files`): the documents', the data API's and the one of the map's parcels."""
    data_api = platform["data_api"]
    unit = json.loads(collect_lane.R2_CONNECTIONS.read_text(encoding="utf-8"))["serving_edition"]["tiles_unit"]
    return {data_api["index_lane"], *data_api["file_lanes"].values()} | {
        job_id for job_id, lane in platform["collect"]["lanes"].items()
        if lane["command"] == collect_lane.BAKE_COMMAND or lane.get("tiles", {}).get("unit") == unit}


def followed(platform, job_id):
    """The bakes whose served documents the documents of bake `job_id` follow, and so waits for (the unit prices the
    buildings': r2-connections.contract.json documents_follow_lane): those that write a prefix it reads. The lane that
    switches the edition reads every bake's lists, for which it is asked once more (SWITCH)."""
    lanes = platform["collect"]["lanes"]
    if job_id == platform["collect"]["serving_edition_lane"] or lanes.get(job_id, {}).get("command") != collect_lane.BAKE_COMMAND:
        return set()
    return {other for other, lane in lanes.items() if other != job_id and lane["command"] == collect_lane.BAKE_COMMAND
            and set(lane["write_prefixes"]) & set(lanes[job_id]["read_prefixes"])}


def started(instance, plan):
    """The records of the plan's runs, retries too: one read a tick, whatever the number of lanes (the code server's
    ticks share a 60 s limit)."""
    return instance.get_run_records(RunsFilter(tags={PLAN_TAG: sorted(plan.values())}))


def spent(records, plan, hourly, now):
    """What the plan's runs have cost so far, on demand; `hourly` {lane: its run's hourly price}."""
    lanes = {key: lane for lane, key in plan.items()}
    return sum(((record.end_time or now) - record.start_time) / 3600 * hourly[lanes[record.dagster_run.tags[PLAN_TAG]]]
               for record in records if record.start_time is not None)


def owed(records, plan, partitions):
    """{lane: its partitions (or [None], its one run) with no successful run of the plan yet}: none for a stage whose
    listing found no partition to run."""
    done = {}
    for run in (record.dagster_run for record in records if record.dagster_run.status == DagsterRunStatus.SUCCESS):
        done.setdefault(run.tags[PLAN_TAG], set()).add(run.tags.get(PARTITION_TAG))
    return {lane: [each for each in partitions.get(lane, [None]) if each not in done.get(key, set())]
            for lane, key in plan.items()}


def read_whole(instance, collector, code_version):
    """Whether `collector`'s newest run read its source to the end, under `code_version`: its `collected` check, which a run
    that left work for the next day (its provider's quota was spent) fails with a warning."""
    key = AssetKey(["collect", collector])
    check = AssetCheckKey(key, COLLECTED)
    newest = instance.event_log_storage.get_latest_asset_check_execution_by_key([check]).get(check)
    if newest is None or newest.status != AssetCheckExecutionRecordStatus.SUCCEEDED:
        return False
    record = alerts.settled(instance, key)
    return record is not None and (record.asset_materialization.tags or {}).get("dagster/code_version") == code_version


def requests(left, plan, upstream, jobs, held=(), whole=None):
    """The run requests of this tick: what is `left` (owed) of each lane of `plan` ({lane: run key}) whose plan inputs
    have nothing left; `jobs` {lane: its job's name}, `held` the lanes whose collection is not whole yet, `whole` {lane
    whose one run builds every 시도: that run's tags} (collect_lane.in_one_run)."""
    asked = []
    for lane, key in sorted(plan.items()):
        if lane in held or any(left[source] for source in upstream.get(lane, ()) if source in plan):
            continue
        for partition in left[lane]:
            asked.append(RunRequest(run_key=key if partition is None else f"{key}:{partition}", job_name=jobs[lane],
                                    partition_key=partition, tags={PLAN_TAG: key, **(whole or {}).get(lane, {})}))
    return asked


def stopped(cost, stop_usd, waiting):
    """The alarm topic's message of a plan that reached its stop with `waiting` lanes to go."""
    return alerts.notification(
        ":octagonal_sign: Approved rebuilds stopped",
        f"{cost:.2f} USD of runs reached the stop of {stop_usd} · {len(waiting)} lanes not asked for · "
        "checks.code_changed.approved_stop_usd resumes them", ["dagster", SENSOR])


def definition(plan, upstream, partitions, jobs, hourly, stop_usd, interval, status, after_whole=None, whole=None):
    """The sensor of `plan` ({lane: run key}); `partitions` {lane: its partition keys, or how to read them of the
    instance}, `jobs` {lane: its lane job},
    `hourly` {lane: its run's hourly price}, `stop_usd` the plan's stop, `status` its default (instigators.rebuilds_status),
    `after_whole` {lane: (the collector it waits for, that collector's code version)}, `whole` as `requests` takes it."""
    @sensor(name=SENSOR, jobs=list(jobs.values()), default_status=status,
            minimum_interval_seconds=interval,
            description="Asks once for each approved lane and each load below one, after the lanes of the plan it reads.")
    def ask(context):
        records = started(context.instance, plan)
        left = owed(records, plan, {lane: parts(context.instance) if callable(parts) else parts
                                    for lane, parts in partitions.items()})
        cost = spent(records, plan, hourly, time.time())
        waiting = sorted(lane for lane, parts in left.items() if parts)
        if waiting and cost >= stop_usd:
            if context.cursor != str(stop_usd):
                alerts.publish(stopped(cost, stop_usd, waiting))
                context.update_cursor(str(stop_usd))
            return SkipReason(f"stopped at {cost:.2f} USD of runs (checks.code_changed.approved_stop_usd {stop_usd}); "
                              f"not asked for: {', '.join(waiting)}")
        held = {lane: collector for lane, (collector, version) in (after_whole or {}).items()
                if left[lane] and not read_whole(context.instance, collector, version)}
        asked = requests(left, plan, upstream, {lane: job.name for lane, job in jobs.items()}, held, whole)
        if asked:
            return asked
        if not waiting:
            return SkipReason("the plan has ended: clear checks.code_changed.approved to give the lanes their sensors back")
        return SkipReason("no lane of the plan is ready to ask for: each waits for a run of one above it" + "".join(
            f"; {lane} waits for {collector} to read its source to the end" for lane, collector in sorted(held.items())))
    return ask


def sensors(loads, assets, platform, job_list, declaration, steps, parted):
    """[the sensor of the owner's approved rebuilds], [] while no approval names a load's code version now; `loads` is
    {job_id: its job}, `assets` the code location's (a lane's multi-asset is named for it), `steps` stages' and `parted`
    {lane of steps: how to read its partitioned stage's partitions of the instance}."""
    def above(job_id):
        return set(collect_lane.producers(job_id, platform, job_list, declaration)) | followed(platform, job_id)

    versions = {each.node_def.name: set(each.code_versions_by_key.values()) for each in assets
                if getattr(each, "node_def", None) and each.node_def.name in loads}
    versions |= {job_id: {collect_lane.files_version(tile_lane.PARTITION_SHAPE)} for job_id in steps if job_id not in loads}
    approvals = approved(platform, versions)
    if not approvals:
        return []
    upstream, first = {job_id: above(job_id) for job_id in loads}, {}
    jobs, lane_of, partitions = dict(loads), {job_id: job_id for job_id in loads}, {}
    for job_id, asked in stages(steps, above).items():
        for stage, job, waits in asked:
            jobs[stage], lane_of[stage], upstream[stage] = job, job_id, waits
        first[job_id], partitions[asked[1][0]] = asked[0][0], parted[job_id]
        if job_id in approvals:  # changed code: every stage, from the first
            approvals[first[job_id]] = approvals.pop(job_id)
    plan, switches = keys(approvals, upstream, set(jobs)), platform["collect"]["serving_edition_lane"]
    if switches in plan:
        jobs[SWITCH], lane_of[SWITCH], upstream[SWITCH] = jobs[switches], switches, edition_lanes(platform)
        plan = keys(approvals, upstream, set(jobs))
    lanes = collect_lane.lanes_here(platform)
    whole = collect_lane.in_one_run(platform, lanes, job_list)
    partitions |= {job_id: sido_partitions.codes(platform) for job_id in plan if job_id in loads
                   and job_id not in whole and collect_lane.cut_into_sido(job_id, lanes[job_id], job_list)}
    after_whole = {first.get(job_id, job_id): (collector, collect_lane.code_version(lanes[collector])) for job_id in plan if job_id in loads
                   and (collector := lanes[job_id].get("after_whole", {}).get("collector"))}
    return [definition(plan, upstream, partitions, {stage: jobs[stage] for stage in plan},
                       {stage: collect_lane.hourly_usd(platform, lane_of[stage]) for stage in plan},
                       platform["checks"]["code_changed"]["approved_stop_usd"],
                       platform["dagster"]["automation"]["minimum_interval_seconds"], instigators.rebuilds_status(platform),
                       after_whole, whole)]
