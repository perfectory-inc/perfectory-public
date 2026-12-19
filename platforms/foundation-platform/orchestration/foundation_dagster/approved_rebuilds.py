"""The owner's approved rebuilds, each lane once, in the lanes' order (coordinator 2026-12-19: January's run as one
decision, Dagster's own pieces, no step a person takes).

The owner approves the code versions code-changed-lanes lists (contract checks.code_changed.approved). A held lane's
run materializes nothing (definitions.py held), so the run that held already handled its code change (CODE_CHANGED)
and the approval alone would start nothing until an input moved, and then each load would run once for every input
that moved at another time. So one sensor asks for the plan, defined only while an approval names a lane's code version
now (january_preview.plan, the plan the preview prices):

- each approved load, and each load below one (collect_lane.producers), runs once: its run key is the lane and a digest
  of the approvals above it, so Dagster asks once however often a tick sees it, and an approval added later asks again
  only for what lies below it;
- a lane is asked for once every lane of the plan it reads has a successful run of the plan (PLAN_TAG; a run retried
  from its failure keeps it), so it reads every rebuilt input in its one run; a lane cut into 시도 is asked for each
  partition, and counts as ended when every partition has;
- the run is the lane job's, with its run tags (role, size, the approval's time ceiling: collect_lane.run_tags), as the
  console's requests run (operator_requests.py).

While approvals are in the contract, this sensor alone starts runs (instigators.default_status: every other one
starts STOPPED), so January is one commit lowering the pause and adding the approvals, and one clearing them once the
plan has ended (its skip reason says so), which gives the lanes back their own sensors.
"""

import hashlib
import json

from dagster import DagsterRunStatus, RunRequest, RunsFilter, SkipReason, sensor

from foundation_dagster import collect_lane
from foundation_dagster import instigators
from foundation_dagster import january_preview
from foundation_dagster import sido_partitions

SENSOR = "approved_rebuilds"
PLAN_TAG = "perfectory-platform/approved-rebuild"
PARTITION_TAG = "dagster/partition"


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


def owed(instance, plan, partitions):
    """{lane: its partitions (or [None], its one run) with no successful run of the plan yet}: one read of the runs a
    tick, whatever the number of lanes (the code server's ticks share a 60 s limit, W136)."""
    runs = instance.get_runs(RunsFilter(tags={PLAN_TAG: sorted(plan.values())}, statuses=[DagsterRunStatus.SUCCESS]))
    done = {}
    for run in runs:
        done.setdefault(run.tags[PLAN_TAG], set()).add(run.tags.get(PARTITION_TAG))
    return {lane: [each for each in partitions.get(lane) or [None] if each not in done.get(key, set())]
            for lane, key in plan.items()}


def requests(left, plan, upstream, jobs):
    """The run requests of this tick: what is `left` (owed) of each lane of `plan` ({lane: run key}) whose plan inputs
    have nothing left; `jobs` {lane: its job's name}."""
    asked = []
    for lane, key in sorted(plan.items()):
        if any(left[source] for source in upstream.get(lane, ()) if source in plan):
            continue
        for partition in left[lane]:
            asked.append(RunRequest(run_key=key if partition is None else f"{key}:{partition}", job_name=jobs[lane],
                                    partition_key=partition, tags={PLAN_TAG: key}))
    return asked


def definition(plan, upstream, partitions, jobs, interval, status):
    """The sensor of `plan` ({lane: run key}); `partitions` {lane: its partition keys}, `jobs` {lane: its lane job},
    `status` its default (instigators.rebuilds_status)."""
    @sensor(name=SENSOR, jobs=list(jobs.values()), default_status=status,
            minimum_interval_seconds=interval,
            description="Asks once for each approved lane and each load below one, after the lanes of the plan it reads.")
    def ask(context):
        left = owed(context.instance, plan, partitions)
        asked = requests(left, plan, upstream, {lane: job.name for lane, job in jobs.items()})
        if asked:
            return asked
        if not any(left.values()):
            return SkipReason("the plan has ended: clear checks.code_changed.approved to give the lanes their sensors back")
        return SkipReason("no lane of the plan is ready to ask for: each waits for a run of one above it")
    return ask


def sensors(loads, assets, platform, job_list, declaration):
    """[the sensor of the owner's approved rebuilds], [] while no approval names a load's code version now; `loads` is
    {job_id: (its tables, its job, subsets)}, `assets` the code location's (a lane's multi-asset is named for it)."""
    versions = {each.node_def.name: set(each.code_versions_by_key.values()) for each in assets
                if getattr(each, "node_def", None) and each.node_def.name in loads}
    approvals = approved(platform, versions)
    if not approvals:
        return []
    upstream = {job_id: set(collect_lane.producers(job_id, platform, job_list, declaration)) for job_id in loads}
    plan = keys(approvals, upstream, set(loads))
    lanes = collect_lane.lanes_here(platform)
    parts = sido_partitions.definition(platform)
    partitions = {job_id: parts.get_partition_keys() for job_id in plan
                  if sido_partitions.partitioned(job_id, lanes[job_id], job_list)}
    return [definition(plan, upstream, partitions, {job_id: loads[job_id][1] for job_id in plan},
                       platform["dagster"]["automation"]["minimum_interval_seconds"], instigators.rebuilds_status(platform))]
