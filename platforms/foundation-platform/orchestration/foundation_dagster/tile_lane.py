"""The map tile bakes as the four assets and the address, each a run of the unit's tile lane (W135): the contract's
`collect.lanes.<id>` with a `tiles` block, whose command (`run-tile-step`) does the step its run names
(FOUNDATION_PLATFORM_LAKEHOUSE_TILE_BAKE_STEP, services/foundation-outbox-publisher/src/tile_assets.rs).

- `tiles/<unit>/inputs`, an observable source asset partitioned by the unit's prefixes (a dynamic partition per
  시도, added as the served table's head holds them): each prefix's input version, the rows and digest sum its 시도
  has at the served table's head. Observed by one run of every prefix once a table the lane reads (its Lakekeeper
  select) was materialized (the sensor `<id>_inputs`), in the run's own task (the step reads catalog metadata only).
- `tiles/<unit>/partitions`, partitioned the same way: one prefix's archive, baked in the lane's tiles task (GDAL and
  tippecanoe, task_lane.run) unless R2 holds the archive of its rows; started when its input version moves
  (eager), or again at the lane's retry tick after a failed run (§4).
- `tiles/<unit>/merged`, of every prefix (AllPartitionMapping): the archives merged and gated in the tiles task, for
  the served head as it is then; its blocking check `gated` is the gates' verdict, a prefix behind the head
  included, so a refusal fails the run and the release in it does not run (§2).
- `tiles/<unit>/release`: the gated merge published (the build, its result, the promotion, the fold of its edits),
  in the tiles task; the step reads the merge's evidence itself and publishes nothing that did not pass.
- `tiles/<unit>/address`: the active release under the address the contract gives the tile gateway (its code
  version): readdressed (the same bytes under a new release, nothing baked) when it names another, proved on the
  tile gateway's `proof_tile`; started when missing and when the address changes.
- `tiles/manifest` (tile_manifest.py), one for every unit, below each `release` and `address`: what the map reads. The
  lane's jobs hold it, so a run started by hand ends with it.

The lane's one automation sensor carries the lane's run tags (its role) to every run of the four. Only `merged` and
`release` are in the lane's pool (one at a time: they write the unit's one release); the prefixes bake at once.
"""

import json
import os
import subprocess

from dagster import (AllPartitionMapping, AssetCheckResult, AssetCheckSeverity, AssetCheckSpec, AssetDep, AssetKey,
                     AssetRecordsFilter, AutomationCondition, AutomationConditionSensorDefinition, DataVersion,
                     DataVersionsByPartition, DynamicPartitionsDefinition, MaterializeResult, RunRequest, asset,
                     define_asset_job, multi_asset_sensor, observable_source_asset)

from foundation_dagster import alerts
from foundation_dagster import code_change
from foundation_dagster import collect_lane
from foundation_dagster import instigators
from foundation_dagster import task_lane

INPUTS, PARTITIONS, MERGED, RELEASE, ADDRESS = "inputs", "partitions", "merged", "release", "address"
# The merge's blocking check: every gate of a release passed, every prefix at the head's version (§2).
GATED = "gated"
# What the inputs step prints its versions on (tile_assets.rs).
INPUTS_LINE = "tile-inputs-json "
OUTCOME_LINE = "foundation-job-outcome "
GROUP = "tiles"
# The one manifest of every unit (tile_manifest.py).
MANIFEST_KEY = AssetKey([GROUP, "manifest"])


def tile_lanes(lanes):
    """{job id: lane} of the tile lanes among `lanes`."""
    return {job_id: lane for job_id, lane in lanes.items() if "tiles" in lane}


def unit(lane):
    return lane["tiles"]["unit"]


def key(lane, part):
    return AssetKey(["tiles", unit(lane), part])


def keys(lane):
    """The lane's assets, in their order (definitions.lane_keys)."""
    return [key(lane, part) for part in (INPUTS, PARTITIONS, MERGED, RELEASE, ADDRESS)]


def prefixes(job_id):
    """The unit's prefixes: one dynamic partition per 시도 the served head holds (only added)."""
    return DynamicPartitionsDefinition(name=f"{job_id}_prefixes")


def gateway():
    return json.loads(collect_lane.R2_CONNECTIONS.read_text(encoding="utf-8"))["vector_tile_gateway"]


def public_tiles_base():
    """The address the contract gives the tile gateway: a release names it for good (the address step moves the active
    one when it changes)."""
    tiles = gateway()
    return f"https://{tiles['public_hostname']}{tiles['request_path']['prefix']}"


def step_environment(lane, step, run_id, **settings):
    """The step's settings, under the lane's prefix, the tile address among them: none secret (the task's RunTask
    overrides carry them)."""
    prefix = lane["env_prefix"]
    env = {f"{prefix}_STEP": step, f"{prefix}_STEP_RUN_ID": run_id,
           f"{prefix}_PUBLIC_TILES_BASE_URL": public_tiles_base()}
    env.update({f"{prefix}_STEP_{name.upper()}": value for name, value in settings.items()})
    return env


def plain_launch(log, extra, summary_line=INPUTS_LINE):
    """collect_lane.collect's launcher for a step in the run's own task: the command as a plain subprocess, its summary
    read from its line. Under no Pipes session the command reports nothing to Dagster; the observation is this step's."""
    def launch(argv, env):
        done = subprocess.run(argv, env={**os.environ, **env, **extra}, stdout=subprocess.PIPE,
                              stderr=subprocess.STDOUT, text=True, encoding="utf-8", errors="replace", check=False)
        summary, word = None, None
        for line in done.stdout.splitlines():
            log(collect_lane.redact(line))
            if line.startswith(summary_line):
                summary = json.loads(line[len(summary_line):])
            elif line.startswith(OUTCOME_LINE):
                word = line[len(OUTCOME_LINE):].strip()
        failed = None if done.returncode == 0 else f"the command exited {done.returncode}"
        return collect_lane.Report(outcome=word, waiting=None, failed=failed, summary=summary,
                                   code=None if done.returncode == 0 else done.returncode)
    return launch


def run_here(context, job_id, lane, platform, step, summary_line):
    """A step that needs no tool and little memory, in the run's own task: its report and its memory facts."""
    import boto3

    region = platform["region"]
    try:
        answer = collect_lane.collect(
            job_id, context.run.run_id, boto3.client("secretsmanager", region_name=region),
            boto3.client("ssm", region_name=region), boto3.client("lambda", region_name=region), context.log.info,
            plain_launch(context.log.info, step_environment(lane, step, context.run.run_id), summary_line))
    except (collect_lane.NotReady, collect_lane.RunFailed) as error:
        raise collect_lane.step_failure(context, job_id, step, error, collect_lane.started_by_inputs(lane)) from None
    return answer["report"], collect_lane.memory_facts(platform, lane, answer["report"], context.log.warning, job_id)


def versions(context, summary):
    """{prefix: input version} the inputs step reported; a step that reported none failed."""
    held = (summary or {}).get("prefixes")
    if not isinstance(held, dict) or not held:
        raise collect_lane.deterministic_failure(context, "the inputs step reported no prefix version")
    return {str(prefix): str(version) for prefix, version in held.items()}


def latest_partitions(context, lane, wanted):
    """The partition each prefix of `wanted` last materialized (its `partition` metadata), or a Failure naming the
    ones without one: a merge waits for every prefix (eager() requests it only then, §2)."""
    found, missing = [], []
    for prefix in sorted(wanted):
        records = context.instance.fetch_materializations(
            AssetRecordsFilter(asset_key=key(lane, PARTITIONS), asset_partitions=[prefix]), limit=1).records
        entry = records[0].asset_materialization.metadata.get("partition") if records else None
        if entry is None:
            missing.append(prefix)
        else:
            found.append(entry.value)
    if missing:
        raise collect_lane.deterministic_failure(context, f"no archive yet of {', '.join(missing)}")
    return found


def compact(value):
    return json.dumps(value, separators=(",", ":"), sort_keys=True)


# What a prefix keeps beside its archive, the recipe it is baked under and the handoff its step writes: their digest is
# the prefixes' code version, so a release that changes any re-materializes every prefix (code_changed) and none is left
# under a name, a recipe or a summary the merge refuses (#2370 renamed the summary; zoning's merge then refused every
# night, 2026-12-12 to 14, as no prefix of it ran again). An archive is named after its rows and its recipe: one that
# neither moves is not baked again, its side files are written again.
PARTITION_SHAPE = ("config/tile-bake-containers.contract.json",
                   "crates/publisher/foundation-publisher-tiles/src/lakehouse_tile_bake_cache.rs",
                   "crates/publisher/foundation-publisher-tiles/src/lakehouse_tile_bake_min_zoom.rs",
                   "crates/publisher/foundation-publisher-tiles/src/lakehouse_tile_bake_recipe.rs",
                   "services/foundation-outbox-publisher/src/parcel_boundary_handoff_export.rs",
                   "services/foundation-outbox-publisher/src/polygon_handoff_export.rs",
                   "services/foundation-outbox-publisher/src/served_handoff.rs",
                   "services/foundation-outbox-publisher/src/zoning_handoff_export.rs")


def partition_condition(lane, code_changed):
    """A prefix bakes when its input version moves (eager), again at the lane's retry tick after a run of it failed (§4:
    else a prefix out of retries stays failed until its input moves, and every merge refuses), and when its code version
    (PARTITION_SHAPE) changes (`code_changed`, definitions.CODE_CHANGED)."""
    retry = (AutomationCondition.execution_failed()
             & AutomationCondition.cron_tick_passed(*collect_lane.cron_of(lane["tiles"]["retry"]))
             & ~AutomationCondition.in_progress()).with_label("failed_and_cron_ticked")
    return (AutomationCondition.eager() | retry | code_changed).with_label("eager_failed_retry_or_code_changed")


def downstream_condition(lane):
    """The merge and the release: eager, and again after a failed run once the lane's retry has ticked and no prefix is
    missing or in progress (W135, 2026-12-10: eager asks again only when a prefix moves, so the parcels' first AWS
    merge, refused by a gate its next release changed, stayed failed while every prefix held still)."""
    retry = (AutomationCondition.execution_failed()
             & AutomationCondition.cron_tick_passed(*collect_lane.cron_of(lane["tiles"]["retry"])).since_last_handled()
             & ~AutomationCondition.in_progress()
             & ~AutomationCondition.any_deps_missing()
             & ~AutomationCondition.any_deps_in_progress()).with_label("failed_and_cron_ticked_deps_ready")
    return (AutomationCondition.eager() | retry).with_label("eager_or_failed_retry_deps_ready")


def definitions(job_id, lane, platform, job_list, code_changed, upstream, held):
    """The four assets of tile lane `job_id`, its automation sensor, its jobs and the sensor observing its inputs once
    an `upstream` asset (the tables it reads) was materialized: [assets], sensor, [jobs], inputs sensor. A prefix starts
    again on `code_changed` (partition_condition), and like a merge of it waits for the owner's approval of its new
    code (`held`, lanes.tile_hold): it then materializes nothing, so the prefix stays owed and the served map as it is."""
    partitions_def = prefixes(job_id)
    inputs_key, partitions_key, merged_key, release_key, address_key = keys(lane)
    description = collect_lane.description(job_id, lane, job_list)

    def waits(context, baked):
        version = held(context, partitions_key, baked)
        if version is not None:
            text = f"held: code version {version} needs the owner's approval"
            context.log.warning(f"{job_id}: {text}")
            code_change.refuse_in_plan(context, job_id, text)
        return version is not None

    def run_task(context, step, **settings):
        """The step in the lane's tiles task (task_lane.run): its outcome, its report's summary and its memory beside
        the task's (collect_lane.memory_facts); a Failure, with that memory, when it failed."""
        code_change.refuse_past_cost(context)
        environment = {**collect_lane.engine_log_environment(),
                       **step_environment(lane, step, context.run.run_id, **settings)}
        try:
            answer = task_lane.run(context, job_id, lane, platform, environment)
        except (collect_lane.NotReady, collect_lane.RunFailed) as error:
            facts = collect_lane.memory_facts(platform, lane, error.report, context.log.warning, job_id)
            raise collect_lane.step_failure(context, job_id, step, error, collect_lane.started_by_inputs(lane),
                                            metadata=facts) from None
        facts = collect_lane.memory_facts(platform, lane, answer["report"], context.log.warning, job_id)
        return answer["outcome"], answer["report"].summary or {}, facts

    @observable_source_asset(key=inputs_key, partitions_def=partitions_def, group_name=GROUP,
                             description=f"Each prefix's input version at the served head ({description}).")
    def inputs(context):
        report, facts = run_here(context, job_id, lane, platform, INPUTS, INPUTS_LINE)
        # An observation records no output metadata: its memory is the run's log line (and its warning near the limit).
        context.log.info(f"{job_id} inputs: {facts}")
        held = versions(context, report.summary)
        known = set(context.instance.get_dynamic_partitions(partitions_def.name))
        added = [prefix for prefix in sorted(held) if prefix not in known]
        if added:
            context.instance.add_dynamic_partitions(partitions_def.name, added)
            context.log.info(f"{job_id}: new prefixes {added}")
        return DataVersionsByPartition(held)

    @asset(key=partitions_key, partitions_def=partitions_def, group_name=GROUP, deps=[inputs_key],
           kinds={"pmtiles"}, automation_condition=partition_condition(lane, code_changed),
           code_version=collect_lane.files_version(PARTITION_SHAPE), output_required=False,
           description="One prefix's archive, cached on R2 by its rows and the recipe.")
    def partitions(context):
        if waits(context, [context.partition_key]):
            return  # yields nothing: a None returned for an optional output materializes the asset (1.13.27)
        outcome, partition, facts = run_task(context, "partition", prefix=context.partition_key)
        if partition.get("prefix") != context.partition_key or not partition.get("key"):
            raise collect_lane.deterministic_failure(context, f"{job_id}: the partition step reported {partition!r}")
        # Every bake materializes (§2: eager() asks a merge only once every prefix has); the archive's name is its
        # content, so the same rows are the same version.
        yield MaterializeResult(data_version=DataVersion(partition["key"]),
                                metadata={"partition": partition, "outcome": outcome, **facts})

    @asset(key=merged_key, group_name=GROUP, pool=collect_lane.pool(job_id, lane, platform), kinds={"pmtiles"},
           deps=[AssetDep(partitions_key, partition_mapping=AllPartitionMapping())],
           automation_condition=downstream_condition(lane), output_required=False,
           check_specs=[AssetCheckSpec(GATED, asset=merged_key, blocking=True, description=(
               "Every gate of a release passed over the merge, and every prefix was baked at the served head's "
               "version."))],
           description="The prefixes' archives merged and gated for the served head.")
    def merged(context):
        wanted = context.instance.get_dynamic_partitions(partitions_def.name)
        if waits(context, wanted):
            yield AssetCheckResult(check_name=GATED, passed=False, severity=AssetCheckSeverity.WARN,
                                   metadata={alerts.NOT_JUDGED: "held: its new code version needs the owner's approval"})
            return
        listed = latest_partitions(context, lane, wanted)
        _, evidence, facts = run_task(context, "merge", partitions=compact(listed))
        if not evidence.get("evidence_key"):
            raise collect_lane.deterministic_failure(context, f"{job_id}: the merge step reported no evidence")
        metadata = {name: evidence[name] for name in ("evidence_key", "snapshot", "merged_key", "partitions",
                                                      "subpixel") if evidence.get(name) is not None}
        refusal = evidence.get("refusal")
        if not evidence.get("passed"):
            # The blocking gate refused the merge: a new run gates the same archives again.
            collect_lane.no_run_retry(context)
        yield MaterializeResult(data_version=DataVersion(evidence["evidence_key"]),
                                metadata={**metadata, "passed": bool(evidence.get("passed")), **facts},
                                check_results=[AssetCheckResult(
                                    check_name=GATED, passed=bool(evidence.get("passed")),
                                    severity=AssetCheckSeverity.ERROR,
                                    metadata={"refusal": refusal} if refusal else {})])

    @asset(key=release_key, group_name=GROUP, pool=collect_lane.pool(job_id, lane, platform), deps=[merged_key],
           kinds={"pmtiles"}, automation_condition=downstream_condition(lane),
           description="The gated merge published as the unit's release.")
    def release(context):
        records = context.instance.fetch_materializations(merged_key, limit=1).records
        metadata = records[0].asset_materialization.metadata if records else {}
        if "evidence_key" not in metadata:
            raise collect_lane.deterministic_failure(context, f"{job_id}: no merge to release")
        # The step reads the evidence and refuses one that did not pass (§2 (나)): a release run alone, or one the
        # blocking check did not hold, publishes nothing ungated.
        outcome, _, facts = run_task(context, "release", evidence_key=metadata["evidence_key"].value)
        return MaterializeResult(metadata={"outcome": outcome, "evidence_key": metadata["evidence_key"].value, **facts})

    # The release's pool too: a readdress and a release both move the unit's one active release.
    @asset(key=address_key, group_name=GROUP, pool=collect_lane.pool(job_id, lane, platform), kinds={"pmtiles"},
           code_version=public_tiles_base(),
           automation_condition=(AutomationCondition.on_missing() | code_changed).with_label("new_or_address_changed"),
           description="The active release under the contract's tile address, readdressed (not baked) if it names another.")
    def address(context):
        outcome, _, facts = run_task(context, ADDRESS, tile=gateway()["proof_tile"])
        return MaterializeResult(metadata={"outcome": outcome, "address": public_tiles_base(), **facts})

    tags = collect_lane.run_tags(platform, job_id, lane, job_list)
    sensor = AutomationConditionSensorDefinition(
        f"{job_id}_automation", target=[partitions_key, merged_key, release_key, address_key], run_tags=tags,
        default_status=instigators.default_status(platform),
        minimum_interval_seconds=platform["dagster"]["automation"]["minimum_interval_seconds"],
        description=f"Bakes, merges and releases {unit(lane)} with the lane's run tags.")
    # Named as every lane's job (definitions.lane_job_name).
    job = define_asset_job(f"{job_id}_job", selection=[merged_key, release_key, MANIFEST_KEY], run_tags=tags,
                           description=f"Merges and releases {unit(lane)} and writes the manifest by hand with the lane's run tags.")
    # The inputs are observed by one run after a table they read moved, never by a condition of the asset: one is judged per
    # partition, and the prefixes are the dynamic partitions the observation itself adds, so before the first one there
    # is none to start it (W135 2026-12-10: the three lanes' sensors judged every tick and started nothing), and after
    # it there would be one observation run per prefix. One run observes every prefix (DataVersionsByPartition).
    # The approved rebuilds ask for each prefix through it (approved_rebuilds.py).
    bake = define_asset_job(f"{job_id}_prefixes", selection=[partitions_key], run_tags=tags,
                            description=f"Bakes one prefix of {unit(lane)} with the lane's run tags.")
    readdress = define_asset_job(f"{job_id}_address", selection=[address_key, MANIFEST_KEY], run_tags=tags,
                                 description=f"Readdresses {unit(lane)}'s active release by hand with the lane's run tags.")
    observe = define_asset_job(f"{job_id}_inputs", selection=[inputs_key], run_tags=tags,
                               description=f"Observes every prefix's input version of {unit(lane)}.")

    # Its first tick sees each table's latest materialization, so a new location observes once.
    @multi_asset_sensor(name=f"{job_id}_inputs", monitored_assets=upstream, job=observe,
                        default_status=instigators.default_status(platform),
                        minimum_interval_seconds=platform["dagster"]["automation"]["minimum_interval_seconds"],
                        description=f"Observes {unit(lane)}'s inputs once a table they read was materialized.")
    def observe_after(context):
        if any(context.latest_materialization_records_by_key().values()):
            context.advance_all_cursors()
            return RunRequest()
        return None

    return [inputs, partitions, merged, release, address], sensor, [job, readdress, observe, bake], observe_after
