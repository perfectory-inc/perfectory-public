"""The AWS code location makes one asset and one job per lane, starts a lane only by its job's condition and
never while it runs, and reports what a run did as Dagster's own events (foundation_dagster/lanes.py).

In process with Dagster 1.13 (skipped where Dagster is not installed), collect_lane.collect replaced:
- a lane is an asset `collect/<job>` with the checks `ready` and `collected`, and its job carries the lane's
  run tags; a handoff lane is defined only while its job is off on the host;
- a run whose command ran materializes the asset, at a new data version (the run's id) when it wrote something
  and at the asset's previous one when not; a lane not ready before its command fails `ready` and materializes
  nothing, one whose command said so materializes at the previous version; a failed run records `collected` failed
  and fails;
- a source that drops what ended has `source_read/<job>` with a FreshnessPolicy at its landed bound, and the run
  materializes it when it read the source to the end;
- every lane has one start condition: a new or missing asset starts on its first evaluation with no hand start (W109f), a collector then once per beat's tick and a load once per change of its inputs' data version, never on a materialization at the same version;
- a lane the contract pauses has no asset, no job and no read check;
- under Dagster's PipesSubprocessClient: test_dagster_aws_pipes.py;
- one run of a lane at a time, however it was started: test_dagster_aws_run_queue.py.

The lane behaviour is tested with the contract's pauses cleared: a pause is a state of the contract, not
of what a running lane does.
"""

import datetime
import functools
import importlib
import json
import logging
import os
import pathlib
import sys
import tempfile
import unittest
import zoneinfo
from unittest import mock

from fake_aws import fake_boto3

try:
    import dagster
except ImportError:  # pragma: no cover - CI installs it
    dagster = None

AWS = pathlib.Path(__file__).resolve().parents[1] / "foundation_dagster"
PLATFORM = pathlib.Path(__file__).resolve().parents[2]


def switched(collect_lane, lanes):
    """The lanes load() defines: every one but a load lane with no Lakekeeper grant yet, which stays paused until its
    switch, as on AWS (definitions.lane_keys refuses it; the lineage lane failed the merge queue, #1888). A lane that
    only reads the catalog and writes serving objects (a map bake) is its own asset."""
    granted = collect_lane.lakekeeper_declaration()["lanes"]
    return {job_id: lane for job_id, lane in lanes.items()
            if not collect_lane.started_by_inputs(lane) or granted.get(job_id, {}).get("write")
            or granted.get(job_id, {}).get("select")}


# A failing step here runs once: the lanes' retry waits minutes (collect.step_retry); a test of the retry asks for it.
ONE_ATTEMPT = {"max_retries": 0, "delay_seconds": 0, "backoff": "EXPONENTIAL", "jitter": "PLUS_MINUS"}
RETRY_AT_ONCE = {"max_retries": 1, "delay_seconds": 0, "backoff": "EXPONENTIAL", "jitter": "PLUS_MINUS"}


def lane_job(module, job_id):
    """The job of lane `job_id` as the location declares it, its condition with it."""
    return next(job for job in module.defs.jobs if job.name == module.lane_job_name(job_id))


def attempts(result):
    """How many times the lane's step started in its run (a retry restarts it)."""
    return sum(event.event_type_value in ("STEP_START", "STEP_RESTARTED") for event in result.all_events)


def waiting_minute(collect_lane):
    """The first minute of the hour the waiting cadence ticks at: the times of a test start that far in, so they step
    across its quarter hours as written."""
    cron, timezone = collect_lane.cron_of(collect_lane.contract()["collect"]["waiting_load"])
    first, _, step = cron.split()[0].partition("-59/")
    assert (step, timezone) == ("15", "UTC") and cron.endswith(" * * * *"), cron
    return int(first)


def night(module, job_id=None, after=None):
    """The tick of `job_id`'s turn (starts.turn; of a load with none above it without one): the first past `after`, else of
    one fixed night."""
    collect_lane = module.collect_lane
    cron, timezone = collect_lane.cron_of(collect_lane.contract()["collect"]["turn"])
    minute, hour = (int(part) for part in cron.split()[:2])
    floor = collect_lane.floors_above(job_id, collect_lane.reading()) if job_id else 0
    zone = zoneinfo.ZoneInfo(timezone)
    day = after.astimezone(zone) if after else datetime.datetime(2026, 11, 28, tzinfo=zone)
    first = day.replace(hour=hour, minute=minute, second=0, microsecond=0) + floor * module.starts.FLOOR
    return first if after is None or first > after else first + datetime.timedelta(days=1)


def load(contract=None, step_retry=ONE_ATTEMPT):
    """foundation_dagster/lanes.py loaded; `contract` the AWS
    contract (by default the real one with every lane's pause cleared), and `step_retry` its lanes' one step retry
    (collect.step_retry; by default one attempt, so a failing run here waits no minutes). Building every lane takes
    seconds, so a process does it once for each retry and release image, and again under a patched collect_lane."""
    from foundation_dagster import collect_lane

    if not AS_IMPORTED:
        AS_IMPORTED.update(vars(collect_lane))
    if contract is None and all(vars(collect_lane)[name] is value for name, value in AS_IMPORTED.items()):
        return loaded_once(json.dumps(step_retry), os.environ.get("DAGSTER_CURRENT_IMAGE"))
    return load_afresh(contract, step_retry)


# collect_lane's names as the first load found them.
AS_IMPORTED = {}


@functools.cache
def loaded_once(step_retry, _image):
    return load_afresh(None, json.loads(step_retry))


def load_afresh(contract, step_retry):
    from foundation_dagster import collect_lane

    real = collect_lane.contract

    def unpaused():
        platform = real()
        for lane in switched(collect_lane, platform["collect"]["lanes"]).values():
            lane.pop("paused", None)
            lane.pop("paused_reason", None)
        if step_retry is not None:
            platform["collect"]["step_retry"] = step_retry
        return platform

    patches = [mock.patch.object(collect_lane, "contract", contract or unpaused)]
    for patch in patches:
        patch.start()
    try:
        sys.modules.pop("aws_collectors_definitions", None)
        spec = importlib.util.spec_from_file_location("aws_collectors_definitions", AWS / "lanes.py")
        module = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(module)
        # What the location's one Component (components.ContractLanes) builds, from this copy so its patches hold.
        module.defs = module.definitions()
        return module, collect_lane
    finally:
        for patch in patches:
            patch.stop()


@unittest.skipIf(dagster is None, "Dagster is not installed here")
class OneAssetAndOneJobPerLane(unittest.TestCase):
    def test_every_lane_has_its_assets(self):
        # SSOT 19: every lane runs here, the host runs none.
        module, collect_lane = load()
        lanes = switched(collect_lane, collect_lane.contract()["collect"]["lanes"])
        declaration = collect_lane.lakekeeper_declaration()
        keys = {key.to_user_string() for key in module.defs.get_repository_def().asset_graph.get_all_asset_keys()}
        lane_keys = set().union(*({key.to_user_string() for key in module.lane_keys(job_id, lane, declaration)}
                                  for job_id, lane in lanes.items()))
        self.assertLessEqual(lane_keys, keys)
        self.assertIn("source_read/onbid_public_auction_collect", keys)

    def test_a_load_lane_s_assets_are_its_tables_and_it_starts_on_its_collectors(self):
        # The sale notice load reads the three collectors here and materializes the two tables it writes
        # (iceberg/<namespace>/<table>); its assets' group is silver.
        module, collect_lane = load()
        graph = module.defs.get_repository_def().asset_graph
        for table in ("industrial_land_sale_notice_fetch_attempt", "industrial_land_sale_notice_attachment"):
            node = graph.get(dagster.AssetKey(["iceberg", "silver", table]))
            self.assertEqual({key.to_user_string() for key in node.parent_keys},
                             {f"collect/industrial_land_sale_notice_{source}_collect" for source in ("factoryon", "ilis", "kicox")})
            self.assertIsNone(node.automation_condition, "its job's")
        job = lane_job(module, "industrial_land_sale_notice_silver")
        self.assertEqual(job.automation_condition.get_label(), "load")
        self.assertEqual(job.run_tags[collect_lane.KIND_TAG], "silver")
        node = graph.get(dagster.AssetKey(["iceberg", "silver", "industrial_land_sale_notice_attachment"]))
        self.assertEqual(node.group_name, "silver")

    def test_a_load_after_a_load_starts_on_its_tables_and_a_ledger_load_is_its_own_asset(self):
        # A load starts on the data version of every lane producing its inputs, loads too. The canonical load reads the
        # profile Gold build's table and writes only the AWS ledger, so it is its own asset.
        module, collect_lane = load()
        graph = module.defs.get_repository_def().asset_graph
        canonical = dagster.AssetKey(["collect", "industrial_complex_canonical_load"])
        node = graph.get(canonical)
        # Its table's current table is an input of its own (collect_lane.input_tables): versioned apart from the table.
        self.assertEqual({key.to_user_string() for key in node.parent_keys},
                         {"iceberg/gold/industrial_complex_profile", "iceberg/gold/industrial_complex_profile__current"})
        self.assertEqual(lane_job(module, "industrial_complex_canonical_load").automation_condition.get_label(), "load")
        # A Gold build starts on its Silver loads' tables.
        gold = graph.get(dagster.AssetKey(["iceberg", "gold", "industrial_complex_profile"]))
        self.assertIn("iceberg/silver/industrial_complex", {key.to_user_string() for key in gold.parent_keys})

    def test_a_load_starts_when_its_own_logic_changes_and_a_lane_carries_its_files_version(self):
        # A release that changes only the pairing rules re-pairs, as the host
        # did on the rules' digest. A load's condition holds Dagster's code_version_changed() until a run is asked
        # for (starts.load), and every lane's assets carry its version: the Rust it runs
        # (code_versions) with the release files it is given (platform_files and their imports).
        module, collect_lane = load()

        def operands(condition):
            found = {type(condition).__name__}
            for child in condition.children:
                found |= operands(child)
            return found

        load_of_one = module.starts.load({}, [dagster.AssetKey("one")], step=True)
        self.assertIn("CodeVersionChangedCondition", operands(load_of_one))
        graph = module.defs.get_repository_def().asset_graph
        lanes = collect_lane.contract()["collect"]["lanes"]
        # The lanes load() defines: a load lane with no write grant yet stays paused until its switch (switched()).
        shipped = switched(collect_lane, lanes)
        self.assertTrue(shipped)
        declaration = collect_lane.lakekeeper_declaration()
        for job_id, lane in shipped.items():
            if "tiles" in lane:
                continue  # a tile lane's assets are its bake's steps (test_dagster_aws_tile_lane.py holds their versions)
            with self.subTest(lane=job_id):
                self.assertRegex(collect_lane.code_version(lane), r"^[0-9a-f]{64}$")
                # A rebuilt table carries its rebuild's (collect_lane.asset_code_version).
                for key in module.lane_keys(job_id, lane, declaration):
                    expected = collect_lane.asset_code_version(lane, key)
                    self.assertRegex(expected, r"^[0-9a-f]{64}$")
                    self.assertEqual(graph.get(key).code_version, expected)

    def test_each_lane_job_carries_its_lane_s_run_tags_and_its_op_its_lane_s_pool(self):
        # Its condition and a person start a lane by its job, which carries the tags; the
        # lane's op is in the lane's pool, so every run of the lane is.
        module, collect_lane = load()
        platform = collect_lane.contract()
        repository = module.defs.get_repository_def()
        # As a code server loads it: Dagster refuses a job named as an op.
        repository.load_all_definitions()
        sensors = {sensor.name: sensor for sensor in repository.sensor_defs}
        for job_id, lane in switched(collect_lane, platform["collect"]["lanes"]).items():
            tags = collect_lane.run_tags(platform, job_id, lane)
            if f"{job_id}_automation" in sensors:
                # A sensor of its own asks by its assets, so it gives the tags its job would.
                self.assertEqual(sensors[f"{job_id}_automation"].run_tags, tags)
            job = repository.get_job(module.lane_job_name(job_id))
            self.assertEqual(job.run_tags, tags, job_id)
            if "tiles" in lane:
                continue  # its ops are its assets' (test_dagster_aws_tile_lane.py holds their pools)
            self.assertEqual({node.definition.pool for node in job.graph.node_dict.values()
                              if node.definition.name == job_id}, {collect_lane.pool(job_id, lane)}, job_id)

    def test_each_sensor_is_evaluated_at_the_contract_s_interval_not_dagster_s_thirty_seconds(self):
        module, collect_lane = load()
        interval = collect_lane.contract()["dagster"]["automation"]["minimum_interval_seconds"]
        sensors = [sensor for sensor in module.defs.get_repository_def().sensor_defs
                   if sensor.name.endswith("_automation")]
        self.assertTrue(sensors)
        self.assertEqual({sensor.minimum_interval_seconds for sensor in sensors}, {interval})
        self.assertGreater(interval, 30)

    def test_every_condition_is_asked_by_one_sensor_and_what_collects_by_another_than_what_builds(self):
        from dagster._core.definitions.asset_key import AssetJobKey
        from dagster._core.definitions.sensor_definition import SensorType

        module, collect_lane = load()
        graph, asked, sensors = module.defs.resolve_asset_graph(), [], {}
        for sensor in module.defs.get_repository_def().sensor_defs:
            if sensor.sensor_type in (SensorType.AUTOMATION, SensorType.AUTO_MATERIALIZE):
                sensors[sensor.name] = {*(sensor.asset_job_keys or ()), *sensor.asset_selection.resolve(graph)}
                asked.extend(sensors[sensor.name])
        # Dagster adds a sensor of its own for a condition no sensor asks (default_automation_condition_sensor).
        self.assertNotIn("default_automation_condition_sensor", sensors)
        automatable = {*graph.automatable_asset_job_keys,
                       *(key for key in graph.get_all_asset_keys() if graph.get(key).automation_condition is not None)}
        self.assertEqual(automatable - set(asked), set(), "a condition nothing asks")
        self.assertEqual(len(asked), len(set(asked)), "asked twice")
        declared, shared = collect_lane.contract()["collect"]["lanes"], sensors["collect_automation"] | sensors["data_automation"]
        defined = {job.name for job in module.defs.jobs}
        lanes = {job_id: lane for job_id, lane in declared.items() if module.lane_job_name(job_id) in defined}
        kept = {AssetJobKey(module.lane_job_name(job_id)) for job_id, lane in lanes.items() if lane.get("management")}
        self.assertTrue(kept)
        self.assertLessEqual(kept, sensors["platform_automation"])
        self.assertFalse(kept & shared)
        # Collecting goes on while nothing is built: one of the two is switched on without the other.
        self.assertEqual({job_id for job_id, lane in lanes.items() if AssetJobKey(module.lane_job_name(job_id)) in shared
                          and (AssetJobKey(module.lane_job_name(job_id)) in sensors["data_automation"])
                          != collect_lane.started_by_inputs(lane)}, set())
        self.assertEqual({job_id for job_id, lane in lanes.items() if lane.get("started_by") != collect_lane.HAND
                          and AssetJobKey(module.lane_job_name(job_id)) not in kept | shared},
                         {job_id for job_id, lane in lanes.items() if "tiles" in lane or f"{job_id}_automation" in sensors})

    def test_a_paused_lane_has_no_asset_no_job_and_no_read_check(self):
        _, collect_lane = load()
        real = collect_lane.contract

        def paused():
            platform = real()
            platform["collect"]["lanes"]["onbid_public_auction_collect"]["paused"] = True
            return platform

        module, _ = load(contract=paused)
        keys = {key.to_user_string() for key in module.defs.get_repository_def().asset_graph.get_all_asset_keys()}
        self.assertNotIn("collect/onbid_public_auction_collect", keys)
        self.assertNotIn("source_read/onbid_public_auction_collect", keys)
        self.assertNotIn(module.lane_job_name("onbid_public_auction_collect"), {job.name for job in module.defs.jobs})
        self.assertIn("collect/pension_workplace_collect", keys)

    def test_a_source_that_drops_what_ended_is_held_to_its_landed_bound(self):
        module, collect_lane = load()
        node = module.defs.get_repository_def().asset_graph.get(dagster.AssetKey(["source_read", "onbid_public_auction_collect"]))
        bound = collect_lane.job("onbid_public_auction_collect")["expected_outcome"]["landed_within_hours"]
        self.assertEqual(node.freshness_policy.fail_window.to_timedelta(), datetime.timedelta(hours=bound))


class Committed:
    """A Pipes session whose command committed snapshot `snapshot` of each of `tables` (the publisher's
    commit_line::report), the tables' data versions, and ended with `summary`."""

    def __init__(self, tables, snapshot, summary=None):
        self.tables, self.snapshot, self.summary = tables, snapshot, summary

    def get_results(self, implicit_materializations=False):
        summary = {"summary": dagster.MetadataValue.json(self.summary)} if self.summary else {}
        return [dagster.MaterializeResult(asset_key=dagster.AssetKey(["iceberg", *table.split(".", 1)]),
                                          metadata={"snapshot_id": dagster.MetadataValue.text(self.snapshot), **summary})
                for table in self.tables]


def ran(word, state_read=None, state_written=None, committed=(), snapshot="7", summary=None):
    """What collect_lane.collect returns for a run whose command reported `word` and committed `committed` (tables)
    at `snapshot`, with its `summary`, and no other Pipes message the step yields."""
    from foundation_dagster import collect_lane

    return {"outcome": word, "state_read": state_read, "state_written": state_written, "seconds": 1.0,
            "report": collect_lane.Report(outcome=word, record=Committed(committed, snapshot, summary) if committed else None,
                                          summary=summary)}


def ran_current(job_id, word):
    """`ran` of load `job_id` that, when it changed something, committed its current tables alone: a load that names no
    table it committed fails (lanes.refuse_unsaid), and these wait for no contract step."""
    from foundation_dagster import collect_lane

    written = collect_lane.lakekeeper_declaration()["lanes"].get(job_id, {}).get("write", [])
    return ran(word, committed=[table for table in written if table.endswith("__current")] if word == "changed" else ())


def passes(table):
    return True, "ERROR", {}


def built_before(module):
    """What a run of a load does past its first build: that one waits for its approval (test_dagster_aws_code_change)."""
    return mock.patch.object(module.code_change, "awaited", module.code_change.changed)


def ran_through_its_contract(job_id, collect, verdict=passes, instance=None, settled=None, step_retry=ONE_ATTEMPT, tags=None,
                             partition=None, patched=None, beside=()):
    """A run of load `job_id` as its job runs it, the load step and then the contract step. `verdict(table)`: (passed,
    severity, findings) of each rule of a table, as contract_checks reports every rule of each table it judges.
    `settled(passed)`: what the publisher answers when the contract step settles the run's candidates
    (collect_lane.settle_candidates; by default it does as asked). `patched`: other names of collect_lane the run finds.
    `beside`: the verdicts contract_checks gives that are no rule's. The result, every verdict reported, and the calls in their order, the approval of a first build before the judging and
    the publish it goes with."""
    module, collect_lane = load(step_retry=step_retry)
    from foundation_dagster import contract_rules

    rules = contract_rules.contract_rules(collect_lane.CONTRACTS)
    region = collect_lane.region_rule_here(collect_lane.lakekeeper_declaration())
    reported, calls = [], []

    def judged(tables, candidates, settings):
        if module.FIRST_BUILD_ENV in settings:
            calls.append(("first build", settings[module.FIRST_BUILD_ENV]))
        calls.append(("judged", candidates))
        reported[:] = [*((table, check, *verdict(table)) for table in tables for check in rules[table]
                         if region or check != contract_rules.REGION_CODES_PAIRED), *beside]
        return list(reported)

    def settles(_job_id, candidates, passed, _parameters, settings):
        if module.FIRST_BUILD_ENV in settings:
            calls.append(("first build", settings[module.FIRST_BUILD_ENV]))
        calls.append(("published" if passed else "discarded", candidates))
        return settled(passed) if settled else []

    definitions = [definition for definition in module.defs.assets
                   if getattr(definition, "node_def", None) and definition.node_def.name == job_id]
    checks = [definition for definition in module.defs.asset_checks if definition.node_def.name == f"{job_id}_contract"]
    with mock.patch.multiple(collect_lane, collect=collect, **(patched or {})), \
            mock.patch.object(collect_lane, "contract_checks",
                              lambda job_id, tables, *rest, candidates=None, settings, **named: judged(tables, candidates, settings)), \
            mock.patch.object(collect_lane, "settle_candidates", settles), built_before(module), fake_boto3():
        job = dagster.Definitions(assets=definitions, asset_checks=checks).resolve_implicit_global_asset_job_def()
        result = job.execute_in_process(instance=instance or dagster.DagsterInstance.ephemeral(), raise_on_error=False,
                                        tags=tags, partition_key=partition)
    return result, reported, calls


@unittest.skipIf(dagster is None, "Dagster is not installed here")
class WhatARunReports(unittest.TestCase):
    JOB = "onbid_public_auction_collect"

    def run_lane(self, collect, instance=None, step_retry=ONE_ATTEMPT, tags=None):
        module, collect_lane = load(step_retry=step_retry)
        asset = next(definition for definition in module.defs.assets if getattr(definition, "node_def", None)
                     and definition.node_def.name == self.JOB)
        with mock.patch.object(collect_lane, "collect", collect), built_before(module), fake_boto3():
            return dagster.materialize([asset], instance=instance, raise_on_error=False, tags=tags), collect_lane

    def versions(self, result):
        return {event.asset_key.to_user_string(): (event.materialization.tags or {}).get("dagster/data_version")
                for event in result.get_asset_materialization_events()}

    def checks(self, result):
        return {event.asset_check_evaluation_data.check_name: event.asset_check_evaluation_data.passed
                for event in result.all_events if event.event_type_value == "ASSET_CHECK_EVALUATION"}

    def materialized(self, result):
        return {event.asset_key.to_user_string() for event in result.get_asset_materialization_events()}

    def test_a_subset_run_tells_the_command_its_tables(self):
        module, collect_lane = load()
        keys = module.lane_keys("silver_refresh_hub_lane_family", {"started_by": "inputs"},
                                collect_lane.lakekeeper_declaration())
        lane = collect_lane.contract()["collect"]["lanes"]["silver_refresh_hub_lane_family"]
        self.assertEqual(module.selected_tables_environment(lane, keys, set(keys)), {})
        self.assertEqual(module.selected_tables_environment(lane, keys, set(keys[1:3])),
                         {f"{lane['env_prefix']}_SELECTED_TABLES": ",".join(".".join(key.path[1:]) for key in keys[1:3])})

    def test_only_a_lane_whose_command_reads_the_selection_runs_some_of_its_tables(self):
        # The contract's selects_tables_reason: a lane of tables that writes all of them each run is asked for all of
        # them together, or a run asked for one would commit the others unrecorded (Dagster drops a subset's
        # unselected results, in_selection) and their readers would never start.
        module, collect_lane = load()
        declaration, lanes = collect_lane.lakekeeper_declaration(), collect_lane.contract()["collect"]["lanes"]
        alone = {job_id for job_id, lane in lanes.items() if collect_lane.started_by_inputs(lane)
                 and module.subsets(lane, module.lane_keys(job_id, lane, declaration))
                 and len(module.lane_keys(job_id, lane, declaration)) > 1}
        self.assertIn("silver_refresh_hub_lane_family", alone)
        self.assertNotIn("court_auction_silver", alone)
        self.assertNotIn("industrial_land_sale_notice_silver", alone)
        asset = next(definition for definition in module.defs.assets if getattr(definition, "node_def", None)
                     and definition.node_def.name == "court_auction_silver")
        self.assertFalse(asset.can_subset)

    def test_a_run_that_wrote_materializes_and_passes_both_checks(self):
        result, _ = self.run_lane(lambda *a, **k: ran("changed", state_read="s", state_written="w"))
        self.assertTrue(result.success)
        self.assertEqual(self.checks(result), {"ready": True, "collected": True})
        self.assertEqual(self.materialized(result), {f"collect/{self.JOB}", f"source_read/{self.JOB}"})
        self.assertEqual(self.versions(result)[f"collect/{self.JOB}"], result.run_id, "a run that wrote: a new version")

    def test_a_quiet_run_passes_its_check_and_materializes_at_the_previous_version(self):
        instance = dagster.DagsterInstance.ephemeral()
        wrote, _ = self.run_lane(lambda *a, **k: ran("changed", state_read="s", state_written="w"), instance)
        result, _ = self.run_lane(lambda *a, **k: ran("unchanged", state_read="s"), instance)
        self.assertTrue(result.success)
        self.assertEqual(self.checks(result), {"ready": True, "collected": True})
        self.assertEqual(self.materialized(result), {f"collect/{self.JOB}", f"source_read/{self.JOB}"})
        self.assertEqual(self.versions(result)[f"collect/{self.JOB}"], wrote.run_id,
                         "nothing new: the version of the run that last wrote, so no load starts")

    def test_a_first_quiet_run_gives_the_asset_its_first_version(self):
        result, _ = self.run_lane(lambda *a, **k: ran("unchanged", state_read="s"))
        self.assertEqual(self.versions(result)[f"collect/{self.JOB}"], result.run_id)

    def test_a_lane_not_ready_fails_ready_and_materializes_nothing(self):
        def not_ready(*args, **kwargs):
            raise collect_lane.NotReady("the source key slot has no value yet")

        _, collect_lane = load()
        result, _ = self.run_lane(not_ready)
        self.assertTrue(result.success)
        self.assertEqual(self.checks(result), {"ready": False, "collected": False})
        self.assertEqual(self.materialized(result), set())

    def test_a_command_that_says_it_is_not_ready_materializes_at_the_previous_version(self):
        _, collect_lane = load()

        def not_ready(*args, **kwargs):
            raise collect_lane.NotReady("silver.t holds no snapshot yet",
                                        collect_lane.Report(waiting="silver.t holds no snapshot yet"))

        instance = dagster.DagsterInstance.ephemeral()
        wrote, _ = self.run_lane(lambda *a, **k: ran("changed", state_read="s", state_written="w"), instance)
        result, _ = self.run_lane(not_ready, instance)
        self.assertTrue(result.success)
        self.assertEqual(self.checks(result), {"ready": False, "collected": False})
        self.assertEqual(self.versions(result), {f"collect/{self.JOB}": wrote.run_id})

    def test_a_load_whose_command_waits_materializes_at_its_version_and_settles_nothing(self):
        # 2026-12-10 (W129): a versions build whose command said its Silver held no snapshot yet materialized nothing,
        # and under Dagster Pipes that failed its run (test_dagster_aws_pipes.UnderPipes). It
        # materializes at the version it had, the first time at the waiting one, and what it last settled stays the run
        # that read: a load that waits for days is not fresh, and its code version is not taken as derived.
        module, collect_lane = load()
        self.JOB = "industrial_land_sale_notice_silver"
        keys = next(definition for definition in module.defs.assets if getattr(definition, "node_def", None)
                    and definition.node_def.name == self.JOB).keys
        what = "silver.t holds no snapshot yet"

        def waits(*args, **kwargs):
            raise collect_lane.NotReady(what, collect_lane.Report(waiting=what))

        instance = dagster.DagsterInstance.ephemeral()
        first, _ = self.run_lane(waits, instance)
        self.assertTrue(first.success)
        self.assertEqual(set(self.versions(first).values()), {collect_lane.WAITING},
                         "no version yet: the waiting one, which names no run that wrote")
        self.assertEqual({module.alerts.settled(instance, each) for each in keys}, {None})
        tables = collect_lane.judged_tables(self.JOB, collect_lane.contract()["collect"]["lanes"][self.JOB])
        wrote, *_ = ran_through_its_contract(self.JOB, lambda *a, **k: ran("changed", committed=tables), instance=instance)
        result, _ = self.run_lane(waits, instance)
        self.assertTrue(result.success)
        self.assertFalse(self.checks(result)["ready"])
        self.assertEqual({self.versions(result)[module.table_key(table).to_user_string()] for table in tables}, {"7"},
                         "nothing downstream starts")
        self.assertEqual({module.alerts.settled(instance, each).run_id for each in keys}, {wrote.run_id})
        written = {each: module.alerts.settled(instance, each) for each in keys}
        self.assertEqual({each: module.settled_code_version(instance, each) for each in keys},
                         {each: record.asset_materialization.tags.get("dagster/code_version")
                          for each, record in written.items()})

    def test_only_an_approved_national_run_may_build_a_current_table_never_built(self):
        module, _ = load()  # a first build reads the parent's whole history
        runs = (("", ""), ("x", "36"), ("ok", ""))
        self.assertEqual([module.first_build_environment(reason, sido) for reason, sido in runs],
                         [{}, {}, {module.FIRST_BUILD_ENV: "ok"}])

    def test_a_load_not_ready_waits_without_failing(self):
        # W109g: 2026-12-01 21:24Z ILIS's new load found its catalog slot empty. Since W131 a Lakekeeper apply that
        # fails no longer holds the platform's back, so a load may meet a missing slot for hours: it waits (its ready
        # check fails, nothing is materialized, the run succeeds) and the waiting cron starts it again
        # (TheConditionStartsIt.test_a_load_that_waits_starts_again_at_each_waiting_tick_until_it_is_ready).
        _, collect_lane = load()

        def not_ready(*args, **kwargs):
            raise collect_lane.NotReady("the catalog client slot has no value yet")

        self.JOB = "industrial_land_sale_notice_silver"
        result, _ = self.run_lane(not_ready)
        self.assertTrue(result.success)
        # Not cut off by a time limit: a waiting load is asked again by the waiting cron, not by cut_off (W121g).
        self.assertEqual(self.checks(result),
                         {"ready": False, "loaded": False, "within_time_limit": True, "not_stopped": True,
                          "within_retry_budget": True})
        self.assertEqual(self.materialized(result), set())

    def test_a_failed_load_records_whether_a_rule_stopped_it(self):
        # A table whose run failed is asked again at the waiting tick (definitions.failed_again) unless a rule ended
        # the run: NOT_STOPPED holds which, per table. (A retry budget of one run after the first: with none, a first
        # failure spends it.)
        _, collect_lane = load()
        self.JOB = "industrial_land_sale_notice_silver"
        verdicts = []
        for report in (None, collect_lane.Report(outcome=collect_lane.STOPPED)):
            def failed(*args, report=report, **kwargs):
                raise collect_lane.RunFailed("publish-industrial-land-sale-notice exited 1 (failed)", report)

            result, _ = self.run_lane(failed, step_retry=RETRY_AT_ONCE)
            self.assertFalse(result.success)
            verdicts.append(self.checks(result)["not_stopped"])
        self.assertEqual(verdicts, [True, False])

    def test_a_run_its_source_refused_says_so_on_the_run_and_a_spent_quota_does_not(self):
        _, collect_lane = load()
        self.JOB = "industrial_complex_notice_collect"
        instance, said = dagster.DagsterInstance.ephemeral(), []
        for summary in ({"blocked": True}, None):
            def stopped(*args, summary=summary, **kwargs):
                raise collect_lane.RunFailed("collect stopped", collect_lane.Report(outcome=collect_lane.STOPPED, summary=summary))

            result, _ = self.run_lane(stopped, instance, step_retry=RETRY_AT_ONCE)
            self.assertFalse(result.success)
            self.assertNotIn("STEP_RESTARTED", [event.event_type_value for event in result.all_events])
            said.append(collect_lane.BLOCKED_TAG in instance.get_run_by_id(result.run_id).tags)
        self.assertEqual(said, [True, False])

    def test_a_step_runs_again_in_its_run_only_on_a_failure_a_retry_can_pass(self):
        # Coordinator 2026-12-11 (collect_lane.retried_in_run): a load's command that exited 1 is asked again by
        # failed_again's next tick, not four more times in the run; an AWS call that failed before the command is the
        # platform's and runs again. A collector's exit 1 runs again; its refusal of the inputs does not.
        _, collect_lane = load()
        restarts = {}
        for job, name, report in (
                ("industrial_land_sale_notice_silver", "load exit 1", collect_lane.Report(failed="x", code=1)),
                ("industrial_land_sale_notice_silver", "load before its command", None),
                ("onbid_public_auction_collect", "collector exit 1", collect_lane.Report(failed="x", code=1)),
                ("onbid_public_auction_collect", "collector refusal",
                 collect_lane.Report(failed="x", code=collect_lane.REFUSED_EXIT))):
            self.JOB = job

            def failed(*args, report=report, **kwargs):
                raise collect_lane.RunFailed("the command failed", report)

            result, _ = self.run_lane(failed, step_retry=RETRY_AT_ONCE)
            self.assertFalse(result.success)
            restarts[name] = sum(event.event_type_value == "STEP_RESTARTED" for event in result.all_events)
        self.assertEqual(restarts, {"load exit 1": 0, "load before its command": 1, "collector exit 1": 1,
                                    "collector refusal": 0})

    def test_a_load_failing_again_with_nothing_changed_stops_past_the_retry_budget_and_counts_its_runs(self):
        # Coordinator 2026-12-10 (W134): a failure that comes back with the lane's code and inputs unchanged is treated
        # as a rule's stop once the lanes' one retry budget (collect.step_retry max_retries, the runs after the first)
        # is spent; its step is no longer retried. The retries of one run count as that run.
        _, collect_lane = load()
        self.JOB = "industrial_land_sale_notice_silver"

        def failed(*args, **kwargs):
            raise collect_lane.RunFailed("publish-industrial-land-sale-notice exited 1 (failed)")

        instance, verdicts, counts, attempts = dagster.DagsterInstance.ephemeral(), [], [], []
        for _ in range(3):
            result, _ = self.run_lane(failed, instance=instance, step_retry=RETRY_AT_ONCE)
            self.assertFalse(result.success)
            verdicts.append(self.checks(result)["not_stopped"])
            stops = [event.asset_check_evaluation_data for event in result.all_events
                     if event.event_type_value == "ASSET_CHECK_EVALUATION"
                     and event.asset_check_evaluation_data.check_name == "not_stopped"]
            counts.append(sorted({each.metadata["failed runs"].value for each in stops}))
            attempts.append(sum(event.event_type_value == "STEP_RESTARTED" for event in result.all_events))
        # Budget 1: the run after the first spends it, and from then on a step is not retried.
        self.assertEqual(verdicts, [True, False, False])
        self.assertEqual(counts, [[1], [2], [3]])
        self.assertEqual(attempts, [1, 0, 0])

    def test_a_failed_run_records_collected_failed_and_fails(self):
        _, collect_lane = load()

        def failed(*args, **kwargs):
            raise collect_lane.RunFailed("collect-data-go-kr-onbid exited 1 (failed)")

        result, _ = self.run_lane(failed)
        self.assertFalse(result.success)
        self.assertEqual(self.checks(result), {"ready": True, "collected": False})


class Ticks(unittest.TestCase):
    """Evaluates the conditions of a loaded location as the daemon's ticks do."""

    def setUp(self):
        # Evaluate as the daemon does. Dagster's ChecksAutomationCondition._get_check_keys narrows the set an asset
        # node gives with &= (1.13.27, and upstream main on 2026-12-10). The in-process AssetGraph gives the node's own
        # set (assets/graph/asset_graph.py AssetNode.check_keys), so there the first any_checks_match(...).allow() on a
        # table narrows it for every later one: waiting() and failed_again() on one table met no check. The daemon
        # evaluates on the workspace graph (_daemon/asset_daemon.py), whose node builds a new set on each call
        # (remote_asset_graph.py RemoteWorkspaceAssetNode.check_keys).
        from dagster._core.definitions.assets.graph.asset_graph import AssetNode

        patch = mock.patch.object(AssetNode, "check_keys", property(lambda node: set(node._check_keys)))
        patch.start()
        self.addCleanup(patch.stop)

    def tick(self, state, module, lanes, at=None, jobs=()):
        """What one tick of the sensors asks of `lanes` (and of `jobs`, by name), {lane: the partitions asked, or None alone},
        as the daemon evaluates them: evaluate_automation_conditions() takes every job of the location or none."""
        from dagster._core.definitions.automation_tick_evaluation_context import AutomationTickEvaluationContext
        from dagster._core.definitions.asset_key import AssetJobKey
        from dagster._daemon.asset_daemon import AssetDaemonCursor

        graph, declaration = module.defs.resolve_asset_graph(), module.collect_lane.lakekeeper_declaration()
        names = {module.lane_job_name(lane): lane for lane in lanes} | {each: each for each in jobs}
        conditioned = {name for name in names if AssetJobKey(name) in graph.automatable_asset_job_keys}
        keys = {key: lane for name, lane in names.items() if name not in conditioned for key in module.lane_keys(
            lane, module.collect_lane.contract()["collect"]["lanes"][lane], declaration)}
        state["tick"] = state.get("tick", 0) + 1
        asked, state["cursor"], _ = AutomationTickEvaluationContext(
            evaluation_id=state["tick"], asset_graph=graph, asset_selection=dagster.AssetSelection.assets(*keys),
            instance=state["instance"], cursor=state.get("cursor") or AssetDaemonCursor.empty(),
            asset_job_keys={AssetJobKey(name) for name in conditioned}, materialize_run_tags={}, observe_run_tags={},
            auto_observe_asset_keys=set(), emit_backfills=False, logger=logging.getLogger("ticks"),
            evaluation_time=at or datetime.datetime.now(datetime.timezone.utc)).evaluate()
        found = {}
        for each in asked:
            lane = names[each.job_name] if each.job_name else keys[each.asset_selection[0]]
            found.setdefault(lane, []).append(each.partition_key)
        return found

    def requests(self, module, lane, times, between=None):
        """How many runs each tick at `times` asks of `lane`, one instance and cursor; `between(i, instance)` runs before
        tick i."""
        state, asked = {"instance": dagster.DagsterInstance.ephemeral()}, []
        for index, at in enumerate(times):
            if between:
                between(index, state["instance"])
            asked.append(len(self.tick(state, module, [lane], at).get(lane, [])))
        return asked


@unittest.skipIf(dagster is None, "Dagster is not installed here")
class TheConditionStartsIt(Ticks):
    """W109f: Dagster 1.13.27's since_last_handled() counts an asset's first evaluation as handled, so eager() never
    started a new asset and the first load and collectors of W109e waited for a hand start. Every lane's one condition
    (starts.py) starts a new or missing asset on its first evaluation, once."""

    LOAD = "industrial_land_sale_notice_silver"

    def test_a_new_collector_starts_at_once_then_at_each_beat_and_never_twice_for_one(self):
        module, collect_lane = load()
        cron, _ = collect_lane.beat(collect_lane.contract()["collect"]["lanes"]["pension_workplace_collect"])
        minute, hour = (int(part) for part in cron.split()[:2])
        day = datetime.datetime(2026, 11, 27, tzinfo=datetime.timezone.utc)
        before = day + datetime.timedelta(hours=hour, minutes=minute) - datetime.timedelta(minutes=5)
        after = [before + datetime.timedelta(minutes=minutes) for minutes in (1, 10, 15)]
        # New: asked on its first evaluation with no hand start, not again; then once after the beat's tick.
        self.assertEqual(self.requests(module, "pension_workplace_collect", [before, *after]), [1, 0, 1, 0])

    def test_a_new_load_starts_at_once_then_once_a_night_on_what_its_inputs_changed(self):
        module, _ = load()
        times = [night(module) + datetime.timedelta(minutes=minutes)
                 for minutes in (-60, -40, -35, -20, 1, 6, 60, 24 * 60 + 1, 24 * 60 + 6, 48 * 60 + 1)]
        versions = {1: ("kicox", "a"), 3: ("ilis", "a"), 6: ("kicox", "b"), 9: ("kicox", "b")}

        def collected(index, instance):
            if index in versions:
                source, version = versions[index]
                instance.report_runless_asset_event(dagster.AssetMaterialization(
                    asset_key=dagster.AssetKey(["collect", f"industrial_land_sale_notice_{source}_collect"]),
                    tags={"dagster/data_version": version}))

        # The rebuild from Bronze starts by itself (W109e launched it by hand); then what two sources changed in a day is
        # one run at the night's turn, what one changed after it the next night's, and a quiet run of a source (materialized
        # at the same version) starts nothing.
        self.assertEqual(self.requests(module, self.LOAD, times, collected), [1, 0, 0, 0, 1, 0, 0, 1, 0, 0])

    def test_what_a_person_changed_starts_a_load_at_once_and_what_a_source_landed_at_its_turn(self):
        module, _ = load()
        key = dagster.AssetKey(["iceberg", "silver", "x_table"])
        landed, asked_for = dagster.AssetKey(["collect", "x_collect"]), dagster.AssetKey(["observed", "x_store"])

        @dagster.asset(key=key, deps=[landed, asked_for],
                       automation_condition=module.starts.load({}, [key], step=True, own_sensor=True))
        def table():
            pass

        defs = dagster.Definitions(assets=[dagster.AssetSpec(landed), dagster.AssetSpec(asked_for), table])
        instance, cursor, asked = dagster.DagsterInstance.ephemeral(), None, []
        for minutes, changed in ((-60, None), (-50, landed), (-40, asked_for), (-30, None), (1, None), (6, landed), (11, asked_for)):
            if changed:
                instance.report_runless_asset_event(dagster.AssetMaterialization(
                    asset_key=changed, tags={"dagster/data_version": str(minutes)}))
            result = dagster.evaluate_automation_conditions(
                defs=defs, instance=instance, cursor=cursor, asset_selection=dagster.AssetSelection.assets(key),
                evaluation_time=night(module) + datetime.timedelta(minutes=minutes))
            cursor = result.cursor
            asked.append(result.total_requested)
        # New; landed: waits; a person: at once, and the run reads what landed too; the turn comes with nothing left to do, so
        # what lands next takes it; a person again: at once.
        self.assertEqual(asked, [1, 0, 1, 0, 0, 1, 1])

    def test_a_load_that_waits_starts_again_at_each_waiting_tick_until_it_is_ready(self):
        # A load whose catalog slot (or a table it reads) is not there yet waits: while its last ready check failed,
        # each tick of the contract's waiting_load cadence starts it once; once a run finds it ready, none does.
        module, collect_lane = load()
        # The lane's first table holds its ready check; its tables run together.
        key = module.lane_keys("industrial_land_sale_notice_silver", {"started_by": "inputs"},
                               collect_lane.lakekeeper_declaration())[0]
        start = datetime.datetime(2026, 11, 27, 0, 1 + waiting_minute(collect_lane), tzinfo=datetime.timezone.utc)
        times = [start + datetime.timedelta(minutes=minutes) for minutes in (0, 5, 10, 16, 20, 31, 46, 61)]

        def ready(passed):
            return dagster.AssetCheckEvaluation(asset_key=key, check_name=module.READY, passed=passed)

        def slot(index, instance):
            # Its first run (asked at 00:01, a new asset) is not ready; the run the 00:15 tick asked finds its slot.
            if index in (1, 4):
                instance.report_runless_asset_event(ready(index == 4))

        # 00:01 new; 00:06 and 00:11 wait for the tick; 00:17 the 00:15 tick; ready from 00:21: none again.
        self.assertEqual(self.requests(module, self.LOAD, times, slot), [1, 0, 0, 1, 0, 0, 0, 0])

    def test_what_a_lane_cut_into_sido_reads_starts_it_once_a_day_every_sido_in_one_run(self):
        module, collect_lane = load()
        platform, key = collect_lane.contract(), module.table_key("gold.parcel_marker")
        declared, job = platform["collect"]["sido_partitions"], "gold_parcel_marker_versions_build"
        node, every = module.defs.resolve_asset_graph().get(key), len(declared["codes"])
        self.assertEqual(node.backfill_policy, dagster.BackfillPolicy.single_run())
        read = min(node.parent_keys)
        times = [night(module, job) + datetime.timedelta(hours=hours, minutes=1)
                 for hours in (-3, -2, -1, 0, 1, 2, 3, 24, 25, 48)]

        def changed(index, instance):
            if index in (2, 5, 6):
                instance.report_runless_asset_event(dagster.AssetMaterialization(
                    asset_key=read, tags={"dagster/data_version": str(index)}))

        # New; a change waits for the turn; two more in one day are the next day's one start; a day without a change none.
        self.assertEqual(self.requests(module, job, times, changed),
                         [every, 0, 0, every, 0, 0, 0, every, 0, 0])

    def test_each_sido_of_a_run_that_waited_is_asked_for_again(self):
        module, collect_lane = load()
        job = "gold_parcel_marker_versions_build"
        codes = collect_lane.contract()["collect"]["sido_partitions"]["codes"]
        now = datetime.datetime.now(datetime.timezone.utc)
        times = [now + datetime.timedelta(minutes=minutes) for minutes in (0, 1, 17, 33)]

        def waits(*_args, **_kwargs):
            raise collect_lane.NotReady("its input", ran(collect_lane.WAITING)["report"])

        for first, last in ((1, 1), (1, 3)):
            tags = dict(zip(collect_lane.PARTITION_RANGE_TAGS, (codes[first], codes[last]), strict=True))

            def runs(index, instance, tags=tags):
                if index in (1, 3):
                    run, *_ = ran_through_its_contract(job, waits if index == 1 else lambda *a, **k: ran("unchanged"),
                                                       instance=instance, tags=tags)
                    self.assertTrue(run.success)

            self.assertEqual(self.requests(module, job, times, runs), [len(codes), 0, last - first + 1, 0])

    def test_a_load_whose_run_failed_is_asked_again_at_each_waiting_tick_and_one_a_rule_stopped_is_not(self):
        # Coordinator 2026-12-10 (W134): the catalog's 503s failed the HUB family and RT on every run from 2026-12-09
        # 15Z, longer than the step's retry; after the fix their conditions never asked again, and W121g re-executed
        # them by hand. While a table's latest run failed, each tick of the waiting cron asks for it once; a run a rule
        # ended (its NOT_STOPPED check failed) is not asked for again.
        module, collect_lane = load(step_retry=RETRY_AT_ONCE)
        job = "industrial_land_sale_notice_silver"
        asset = next(definition for definition in module.defs.assets if getattr(definition, "node_def", None)
                     and definition.node_def.name == job)
        start = datetime.datetime(2026, 11, 27, 0, 1 + waiting_minute(collect_lane), tzinfo=datetime.timezone.utc)
        times = [start + datetime.timedelta(minutes=minutes) for minutes in (0, 5, 15, 20, 30, 45, 60)]

        def fails(report):
            def failed(*args, **kwargs):
                raise collect_lane.RunFailed("publish-industrial-land-sale-notice exited 1 (failed)", report)
            return failed

        def run(index, instance):
            # The run asked at 00:01 (a new asset) fails on a cut; the one asked at 00:31 a rule stops.
            outcome = {1: None, 5: collect_lane.Report(outcome=collect_lane.STOPPED)}
            if index in outcome:
                with mock.patch.object(collect_lane, "collect", fails(outcome[index])), \
                        built_before(module), fake_boto3():
                    self.assertFalse(dagster.materialize([asset], instance=instance, raise_on_error=False).success)

        # 00:01 new; 00:06 waits for the tick; 00:16 and 00:31 the ticks ask again; 00:46 and 01:01: stopped, none.
        self.assertEqual(self.requests(module, job, times, run), [1, 0, 1, 0, 1, 0, 0])

    def test_a_load_failing_with_nothing_changed_is_asked_again_up_to_its_budget_and_again_once_its_inputs_change(self):
        # Coordinator 2026-12-10 (W134): after #2200, seven lanes that failed on an R2 403 and on a refused argument were
        # asked again at every waiting tick, each run holding a task for its step's retries. Past the retry budget with
        # the lane's code and inputs unchanged, no tick asks; a change of an input asks for it and starts a new count.
        module, collect_lane = load(step_retry=RETRY_AT_ONCE)
        job = "industrial_land_sale_notice_silver"
        key = module.lane_keys(job, {"started_by": "inputs"}, collect_lane.lakekeeper_declaration())[0]
        asset = next(definition for definition in module.defs.assets if getattr(definition, "node_def", None)
                     and definition.node_def.name == job)
        upstream = sorted(asset.asset_deps[key], key=dagster.AssetKey.to_user_string)[0]
        turn = night(module, job)
        # The last waiting tick before the lane's turn.
        tick = turn - datetime.timedelta(minutes=(turn.minute - waiting_minute(collect_lane)) % 15 or 15)
        times = [*(tick + datetime.timedelta(minutes=minutes, seconds=10) for minutes in (-45, -40, -30, -25, -15, 0)),
                 *(turn + datetime.timedelta(seconds=seconds) for seconds in (20, 40)),
                 *(tick + datetime.timedelta(minutes=minutes) for minutes in (16, 20, 31))]

        def failed(*args, **kwargs):
            raise collect_lane.RunFailed("publish-industrial-land-sale-notice exited 1 (failed)")

        def run(index, instance):
            # The first two runs asked fail (the second spends the budget of one); an input moves before the lane's turn,
            # and the run it asked fails at once as the first of a new count.
            if index == 6:
                instance.report_runless_asset_event(dagster.AssetMaterialization(
                    asset_key=upstream, tags={"dagster/data_version": "moved"}))
            if index in (1, 3, 7):
                with mock.patch.object(collect_lane, "collect", failed), \
                        built_before(module), fake_boto3():
                    self.assertFalse(dagster.materialize([asset], instance=instance, raise_on_error=False).success)

        # New; a waiting tick; two more: spent, none; the turn, for the input moved; then the waiting ticks.
        self.assertEqual(self.requests(module, job, times, run), [1, 0, 1, 0, 0, 0, 1, 0, 1, 0, 1])

    def released(self, *images):
        """(definitions of the lanes as the release `image` ships them, collect_lane) of each of `images`."""
        loaded = []
        for image in images:
            with mock.patch.dict(os.environ, {"DAGSTER_CURRENT_IMAGE": image}):
                loaded.append(load(step_retry=RETRY_AT_ONCE))
        return loaded

    def end_run(self, module, collect_lane, job, outcome, instance, partition=None):
        """A run of lane `job` that ends `outcome`: "changed", "failed", "rule" (a rule's stop), or a code it exits with."""
        asset = next(definition for definition in module.defs.assets if getattr(definition, "node_def", None)
                     and definition.node_def.name == job)

        def command(*args, **kwargs):
            if outcome == "changed":
                return ran_current(job, "changed")
            report = {"rule": collect_lane.Report(outcome=collect_lane.STOPPED), "failed": None}
            raise collect_lane.RunFailed("the command failed", report[outcome] if outcome in report
                                         else collect_lane.Report(failed=f"exit {outcome}", code=outcome))

        with mock.patch.object(collect_lane, "collect", command), \
                built_before(module), fake_boto3():
            result = dagster.materialize([asset], instance=instance, raise_on_error=False, partition_key=partition)
        self.assertEqual(result.success, outcome == "changed")

    def ask(self, state, module, lanes, minute, jobs=()):
        """What the tick at `minute` (between two waiting ticks) asks of `lanes` and `jobs` (tick)."""
        return self.tick(state, module, lanes, datetime.datetime(2026, 11, 27, 0, waiting_minute(module.collect_lane) + minute,
                                                                tzinfo=datetime.timezone.utc), jobs)

    def test_a_new_release_asks_once_for_the_loads_stopped_on_a_spent_budget_and_for_no_other(self):
        # A lane that runs only the publisher's Rust has no code version of its own: one that spent its budget stayed
        # stopped after the fix deployed until an input moved. The first evaluation (sensors switched on) asks nothing;
        # a new release asks for the spent load alone, not for one a rule stopped or one that ended well; once.
        (first, collect_lane), (second, _), (third, _) = self.released("release-1", "release-2", "release-3")
        jobs = {"industrial_land_sale_notice_silver": ("changed", "failed", "failed"),
                "factory_points_sync": ("changed", "rule"), "silver_industrial_complexes": ("changed",)}
        spent, every, state = self.LOAD, list(jobs), {"instance": dagster.DagsterInstance.ephemeral()}
        for job, outcomes in jobs.items():
            for outcome in outcomes:
                self.end_run(first, collect_lane, job, outcome, state["instance"])
        self.assertEqual(self.ask(state, first, every, 1), {}, "the first evaluation")
        self.assertEqual(self.ask(state, first, every, 2), {}, "the release it stopped in")
        self.assertEqual(self.ask(state, second, every, 3), {spent: [None]}, "a new release")
        self.assertEqual(self.ask(state, second, every, 4), {}, "the same release")
        self.end_run(second, collect_lane, spent, "failed", state["instance"])
        self.assertEqual(self.ask(state, second, every, 5), {}, "it failed again in the same release")
        self.assertEqual(self.ask(state, third, every, 6), {spent: [None]}, "the next release")

    def test_a_load_whose_budget_an_old_release_s_run_spends_after_the_release_is_asked_again_once(self):
        # The change of release is seen on one tick; it holds until the lane's sensor asks (until_asked).
        (first, collect_lane), (second, _) = self.released("release-1", "release-2")
        job, state = self.LOAD, {"instance": dagster.DagsterInstance.ephemeral()}
        for outcome in ("changed", "failed"):
            self.end_run(first, collect_lane, job, outcome, state["instance"])
        self.assertEqual([self.ask(state, first, [job], 1), self.ask(state, second, [job], 2)], [{}, {}])
        self.end_run(first, collect_lane, job, "failed", state["instance"])
        self.assertEqual(self.ask(state, second, [job], 3), {job: [None]})
        self.assertEqual(self.ask(state, second, [job], 4), {})

    def test_a_new_release_asks_a_lane_cut_into_sido_for_the_one_that_spent_its_budget(self):
        (first, collect_lane), (second, _) = self.released("release-1", "release-2")
        job, state = "gold_parcel_marker_versions_build", {"instance": dagster.DagsterInstance.ephemeral()}
        codes = first.sido_partitions.codes(collect_lane.contract())
        for code in codes:
            self.end_run(first, collect_lane, job, "changed", state["instance"], code)
        # Another 시도's failure is its own count: it is asked for again at the waiting tick, the spent one is not.
        for code in (codes[1], codes[1], codes[2]):
            self.end_run(first, collect_lane, job, "failed", state["instance"], code)
        self.assertEqual(self.ask(state, first, [job], 1), {})
        self.assertEqual(self.ask(state, second, [job], 2), {job: [codes[1]]})
        self.assertEqual(self.ask(state, second, [job], 3), {})
        self.assertEqual(self.ask(state, second, [job], 16), {job: [codes[2]]})

    def test_a_family_run_stopped_at_its_time_limit_is_asked_again_once_at_once(self):
        # A family's run ends at its time limit and the next starts there. The run records the lane's within-time-limit check
        # failed when it did not reach every table; a run that waited or failed records it passed.
        module, collect_lane = load()
        family = "silver_refresh_hub_lane_family"
        keys = module.lane_keys(family, {"started_by": "inputs"}, collect_lane.lakekeeper_declaration())
        self.assertGreater(len(keys), 3)
        state, asked = {"instance": dagster.DagsterInstance.ephemeral()}, []
        for index in range(5):
            for each in {1: keys[:2], 3: keys}.get(index, []):
                state["instance"].report_runless_asset_event(dagster.AssetMaterialization(asset_key=each))
            if index in (1, 3):
                state["instance"].report_runless_asset_event(dagster.AssetCheckEvaluation(
                    asset_key=keys[0], check_name=module.WITHIN_TIME_LIMIT, passed=index == 3))
            # At the clock's own time: the check evaluations reported between ticks are stamped now.
            asked.append(len(self.tick(state, module, [family]).get(family, [])))
        # New tables start at once; then what the run did not reach; then nothing.
        self.assertEqual(asked, [1, 1, 0, 0, 0])

    def test_what_a_failed_collection_landed_starts_the_load_at_the_next_that_ends_well(self):
        module, collect_lane = load()
        job, key = "pension_workplace_collect", dagster.AssetKey(["iceberg", "silver", "x_table"])
        collection = next(each for each in module.defs.assets if getattr(each, "op", None) and each.op.name == job)

        @dagster.asset(key=key, deps=[dagster.AssetKey(["collect", job])],
                       automation_condition=module.starts.load({}, [key], step=True, own_sensor=True, floor=None))
        def table():
            pass

        instance, state = dagster.DagsterInstance.ephemeral(), {}

        def collects(outcome, landed_at=None):
            def collect(*args, **kwargs):
                if outcome == "failed":
                    raise collect_lane.RunFailed("one of two files failed", collect_lane.Report(outcome=None, summary=None))
                return {"outcome": outcome, "state_read": None, "state_written": None, "seconds": 1.0,
                        "report": collect_lane.Report(outcome=outcome, summary={"last_landed_at": landed_at})}

            with mock.patch.object(collect_lane, "collect", collect), fake_boto3():
                return dagster.materialize([collection], instance=instance, raise_on_error=False).success

        def asked():
            result = dagster.evaluate_automation_conditions(
                defs=dagster.Definitions(assets=[dagster.AssetSpec(["collect", job]), table]), instance=instance,
                cursor=state.get("cursor"), asset_selection=dagster.AssetSelection.assets(key))
            state["cursor"] = result.cursor
            if result.total_requested:
                self.assertTrue(dagster.materialize([dagster.AssetSpec(["collect", job]), table], instance=instance,
                                                    selection=[key]).success)
            return result.total_requested

        first, second = "2099-01-01T00:00:00.000000Z", "2099-01-02T00:00:00.000000Z"
        self.assertTrue(collects("changed", first))
        self.assertEqual([asked(), asked()], [1, 0])
        self.assertTrue(collects("unchanged", first))
        self.assertEqual(asked(), 0, "nothing landed since")
        self.assertFalse(collects("failed"))
        self.assertEqual(asked(), 0, "a failed run gives no version")
        self.assertTrue(collects("unchanged", second), "the next lands nothing: Bronze holds what the failed one landed")
        self.assertEqual([asked(), asked()], [1, 0])

    def test_a_code_change_while_a_run_of_the_old_code_is_in_progress_starts_the_load_once_that_run_ends(self):
        # W129, 2026-12-10 (coordinator, W134): the ownership load's run of 15:35-15:56Z was in progress when its code
        # changed; code_version_changed() was true on that one tick only, the run's materialization handled it, and the
        # new code never ran. The change now holds until the lane's sensor asks: the tick after the run ends, once.
        module, _ = load()
        key, source = dagster.AssetKey(["iceberg", "silver", "x_table"]), dagster.AssetKey(["collect", "x_collect"])
        start = datetime.datetime(2026, 11, 27, tzinfo=datetime.timezone.utc)
        state = {}

        def lane(version, during=None):
            @dagster.asset(key=key, deps=[source], code_version=version,
                           automation_condition=module.starts.load({}, [key], step=True, own_sensor=True))
            def table():
                if during:
                    during()

            return [dagster.AssetSpec(source), table]

        def ask(version, minute):
            result = dagster.evaluate_automation_conditions(
                defs=dagster.Definitions(assets=lane(version)), instance=state["instance"], cursor=state.get("cursor"),
                asset_selection=dagster.AssetSelection.assets(key), evaluation_time=start + datetime.timedelta(minutes=minute))
            state["cursor"] = result.cursor
            return result.total_requested

        def fresh():
            state.clear()
            state["instance"] = dagster.DagsterInstance.ephemeral()

        fresh()
        asked = [ask("a", 0), ask("a", 1)]
        # The old code's run is in progress when the new code is first evaluated.
        run = dagster.materialize(lane("a", during=lambda: asked.append(ask("b", 2))), instance=state["instance"],
                                  selection=[key])
        self.assertTrue(run.success)
        asked += [ask("b", 3), ask("b", 4), ask("b", 5)]
        # 00:00 new; 00:02 in progress: none; 00:03 the old run ended: asks once; then none.
        self.assertEqual(asked, [1, 0, 0, 1, 0, 0])

        # The same old run with no code change asks nothing after it.
        fresh()
        asked = [ask("a", 0), ask("a", 1)]
        self.assertTrue(dagster.materialize(lane("a"), instance=state["instance"], selection=[key]).success)
        self.assertEqual(asked + [ask("a", 3), ask("a", 4)], [1, 0, 0, 0])

        # A change seen on the tick after a request asks once more: that request's run may have run the old code.
        fresh()
        self.assertEqual([ask("a", 0), ask("b", 1), ask("b", 2)], [1, 1, 0])

    def test_the_first_tick_over_every_load_asks_what_was_never_built_and_a_change_reaches_each_lane_once(self):
        # The sensor asks every lane in one tick, and its first one reads no cursor of the sensors before it: what ran is not
        # asked for again. A table then reaches what reads it, itself and through others, in one run of each.
        module, collect_lane = load()
        lanes, graph = switched(collect_lane, collect_lane.contract()["collect"]["lanes"]), module.defs.resolve_asset_graph()
        declaration, state, minute = collect_lane.lakekeeper_declaration(), {"instance": dagster.DagsterInstance.ephemeral()}, 1
        conditioned = {job.name for job in module.defs.jobs if getattr(job, "automation_condition", None) is not None}
        loads = {job_id: module.lane_keys(job_id, lane, declaration) for job_id, lane in lanes.items()
                 if collect_lane.started_by_inputs(lane) and module.lane_job_name(job_id) in conditioned}
        # A lane by edition lists its editions first, and exports each: its two steps are jobs of their own.
        edition_lane, steps = module.edition_lane, {}
        for job_id in [each for each in loads if edition_lane.by_edition(lanes[each])]:
            steps[edition_lane.stage_job(job_id, edition_lane.EDITIONS)] = [
                edition_lane.editions_key(job_id), edition_lane.exports_key(job_id)]
        self.assertTrue(steps)
        makes, versions = {**loads, **steps}, {}

        def built(key, version):
            versions[key] = version
            parts = graph.get(key).partitions_def
            if isinstance(parts, dagster.DynamicPartitionsDefinition):
                state["instance"].add_dynamic_partitions(parts.name, ["99990101"])  # a file, an edition
            for part in [None] if parts is None else parts.get_partition_keys(dynamic_partitions_store=state["instance"]):
                state["instance"].report_runless_asset_event(dagster.AssetMaterialization(
                    asset_key=key, partition=part, tags={"dagster/data_version": version}))

        never = "industrial_land_sale_notice_silver"
        for key in graph.get_all_asset_keys() - set(loads[never]):
            built(key, "1")

        def ask(minute):
            return self.ask(state, module, loads, minute, steps)

        self.assertEqual(set(ask(minute)), {never})
        for key in loads[never]:
            built(key, "1")
        self.assertEqual(ask(minute + 1), {})

        # The beat of a load that has one has passed since.
        before = night(module) - datetime.timedelta(hours=1)
        for job_id in self.tick(state, module, loads, before, steps):
            self.assertIn("beat", lanes[job_id])
            for key in loads[job_id]:
                built(key, "1")
        built(dagster.AssetKey(["iceberg", "silver", "parcel_boundary"]), "2")
        self.assertEqual(self.tick(state, module, loads, before + datetime.timedelta(minutes=5), steps), {}, "before its turn")
        after = collect_lane.reading()
        turns = [night(module) + datetime.timedelta(minutes=5 * ticks) for ticks in range(
            40 + 2 * max(collect_lane.floors_above(job_id, after) for job_id in loads))]
        read, asked, last = {}, [], night(module, max(loads, key=lambda job_id: collect_lane.floors_above(job_id, after)))
        for minute, at in enumerate(turns, start=3):
            found = self.tick(state, module, loads, at, steps)
            if not found and at > last:
                break
            asked += found
            inputs = {job_id: {dep: versions.get(dep) for key in makes[job_id] for dep in graph.get(key).parent_keys
                               if dep not in makes[job_id]}
                      for job_id in found}
            read |= inputs
            for job_id in found:
                for key in makes[job_id]:
                    built(key, f"{minute}")
        self.assertEqual(found, {}, "it comes to rest")
        self.assertGreater(len(asked), 5)
        self.assertEqual([job_id for job_id in set(asked) if asked.count(job_id) > 1], [], "twice for one change")
        self.assertEqual({job_id: [dep.to_user_string() for dep, version in inputs.items() if versions.get(dep) != version]
                          for job_id, inputs in read.items() if any(versions.get(dep) != version for dep, version in inputs.items())},
                         {}, "left on what was there before")

    def test_an_input_that_changed_while_the_lane_ran_starts_it_once_after_that_run(self):
        module, collect_lane = load()
        state, asked = {"instance": dagster.DagsterInstance.ephemeral()}, []
        asset = next(definition for definition in module.defs.assets if getattr(definition, "node_def", None)
                     and definition.node_def.name == self.LOAD)

        def ask(at=None):
            asked.append(len(self.tick(state, module, [self.LOAD], at).get(self.LOAD, [])))

        def command(*_args, **_kwargs):
            ask()
            state["instance"].report_runless_asset_event(dagster.AssetMaterialization(
                asset_key=dagster.AssetKey(["collect", "industrial_land_sale_notice_kicox_collect"]),
                tags={"dagster/data_version": "landed meanwhile"}))
            ask()
            return ran_current(self.LOAD, "changed")

        ask()
        with mock.patch.object(collect_lane, "collect", command), built_before(module), fake_boto3():
            self.assertTrue(dagster.materialize([asset], instance=state["instance"]).success)
        turn = night(module, self.LOAD, datetime.datetime.now(datetime.timezone.utc) + datetime.timedelta(minutes=5))
        for minutes in (-1, 1, 6):
            ask(turn + datetime.timedelta(minutes=minutes))
        # New; while it runs and once it ended, nothing; at its turn the change it may not have read; then nothing.
        self.assertEqual(asked, [1, 0, 0, 0, 1, 0])

    def test_every_lane_has_the_one_condition_on_its_job_or_on_its_asset_and_a_hand_lane_none(self):
        module, collect_lane = load()
        repository = module.defs.get_repository_def()
        graph, lanes = repository.asset_graph, switched(collect_lane, collect_lane.contract()["collect"]["lanes"])
        declaration = collect_lane.lakekeeper_declaration()
        jobs = {each.name: each.automation_condition for each in module.defs.jobs if hasattr(each, "automation_condition")}
        for job_id, lane in lanes.items():
            if "tiles" in lane:
                continue  # its assets' own conditions (test_dagster_aws_tile_lane.py)
            on_assets = {graph.get(key).automation_condition for key in module.lane_keys(job_id, lane, declaration)}
            on_job = jobs[module.lane_job_name(job_id)]
            if lane.get("started_by") == collect_lane.HAND:
                self.assertEqual((on_job, on_assets), (None, {None}), job_id)
                continue
            [condition] = ({on_job} | on_assets) - {None}
            self.assertNotIn("InitialEvaluationCondition", repr(condition), job_id)


@unittest.skipIf(dagster is None, "Dagster is not installed here")
class TheContractHoldsTheLoad(unittest.TestCase):
    """W109f: a switched table's data contract is held where its load runs. Every rule of each Lakekeeper table a load
    lane writes is a blocking check of the AWS location, run in the load's run after it materializes, so a failure
    fails the run and the run failure alarm (alerts.py) reports it; a run that wrote nothing, its tables at their
    previous data version, judges none: each is not judged, as Dagster wants a result of each (definitions.in_selection)."""

    LOAD = "industrial_land_sale_notice_silver"

    def test_every_rule_of_every_switched_table_is_a_blocking_check(self):
        module, collect_lane = load()
        from foundation_dagster import contract_rules

        rules = contract_rules.contract_rules(collect_lane.CONTRACTS)
        declaration = collect_lane.lakekeeper_declaration()
        graph = module.defs.get_repository_def().asset_graph
        declared = {(key.asset_key.to_user_string(), key.name): graph.get_check_spec(key).blocking
                    for key in graph.asset_check_keys if key.name.startswith(contract_rules.PREFIX)}
        # The region rule joins once the 법정동 code tables it reads are on the catalog (the root switch).
        # A current table (<table>__current) has no data contract: its parent's rules are judged.
        region = collect_lane.region_rule_here(declaration)
        wanted = {(module.table_key(table).to_user_string(), check): True
                  for grants in declaration["lanes"].values() for table in grants.get("write", []) if table in rules
                  for check in rules[table] if region or check != contract_rules.REGION_CODES_PAIRED}
        self.assertTrue(wanted)
        self.assertEqual(declared, wanted)

    def tables(self):
        """The tables the load commits: a current table follows its parent once that is published."""
        _, collect_lane = load()
        return collect_lane.judged_tables(self.LOAD, collect_lane.contract()["collect"]["lanes"][self.LOAD])

    def run_load(self, word, verdict, instance=None, snapshot="7", **named):
        result = ran(word, committed=self.tables() if word == "changed" else (), snapshot=snapshot)
        run, self.reported, self.calls = ran_through_its_contract(self.LOAD, lambda *a, **k: result, verdict, instance, **named)
        return run

    def evaluations(self, result):
        return {(event.asset_check_evaluation_data.asset_key.to_user_string(), event.asset_check_evaluation_data.check_name):
                event.asset_check_evaluation_data.passed
                for event in result.all_events if event.event_type_value == "ASSET_CHECK_EVALUATION"
                and event.asset_check_evaluation_data.check_name.startswith("contract_")}

    def test_a_load_that_wrote_runs_them_and_passes(self):
        result = self.run_load("changed", lambda table: (True, "ERROR", {}))
        self.assertTrue(result.success)
        self.assertEqual(set(self.evaluations(result).values()), {True})
        self.assertEqual(len(self.evaluations(result)), len(self.reported))
        self.assertIn("contract_rows_by_sido", {check for _, check, *_ in self.reported})

    def test_a_failed_rule_fails_the_run_so_the_alarm_reports_it(self):
        result = self.run_load("changed", lambda table: (table.endswith("attempt"), "ERROR", {"missing_columns": "x"}))
        self.assertFalse(result.success)
        self.assertIn(False, self.evaluations(result).values())

    def shown(self, instance):
        """What Dagster shows of the load's tables: the data version of each, and the run that last settled it."""
        module, _ = load()
        keys = [module.table_key(table) for table in self.tables()]
        return ({module.version_of(instance.get_latest_materialization_event(key)) for key in keys},
                {getattr(module.alerts.settled(instance, key), "run_id", None) for key in keys})

    def test_the_rows_are_judged_on_the_run_s_candidates_and_take_their_version_once_published(self):
        module, _ = load()
        instance = dagster.DagsterInstance.ephemeral()
        result = self.run_load("changed", passes, instance)
        candidates = ",".join(f"{table}=candidate-{result.run_id}" for table in self.tables())
        self.assertEqual(self.calls, [("judged", candidates), ("published", candidates)])
        self.assertEqual(self.shown(instance), ({"7"}, {result.run_id}))
        # Before the publish the tables stood at no version a reader could have read, and the second record holds what
        # the load was built from: its code version and its inputs' versions.
        for table in self.tables():
            published, loaded = (record.asset_materialization
                                 for record in instance.fetch_materializations(module.table_key(table), limit=5).records)
            self.assertIn(module.alerts.CANDIDATE, loaded.metadata)
            self.assertNotEqual(loaded.tags["dagster/data_version"], "7")
            without = {name: {key: value for key, value in each.items() if key != "dagster/data_version"}
                       for name, each in (("loaded", loaded.tags), ("published", published.tags))}
            self.assertTrue(without["loaded"]["dagster/code_version"])
            self.assertEqual(without["published"], without["loaded"])

    def test_a_table_rebuilt_a_sido_a_run_settles_every_sido_when_the_last_one_publishes_it(self):
        module, _ = load()
        job, table, instance = "gold_parcel_marker_versions_build", "gold.parcel_marker", dagster.DagsterInstance.ephemeral()
        waits = {"table": table, "branch": "rebuild-x", "published": None, "waits_for": ["11"]}
        for sido, answer, readable in (("36", waits, []), ("11", {"published": {"table": table}}, ["11", "36"])):
            run, *_ = ran_through_its_contract(
                job, lambda *a, **k: ran("changed", committed=[table]), instance=instance, partition=sido,
                patched={"rebuild_branches": lambda *_: {table: "rebuild-x"}, "publish_rebuilds": lambda *_, line=answer: [line]})
            self.assertTrue(run.success)
            self.assertEqual([each for each in ("11", "36") if module.alerts.settled(instance, module.table_key(table), each)],
                             readable)

    def test_one_run_of_several_sido_publishes_each_it_built_then_fails_for_the_one_refused(self):
        module, collect_lane = load()
        job, table = "gold_parcel_marker_versions_build", "gold.parcel_marker"
        key, codes = module.table_key(table), collect_lane.contract()["collect"]["sido_partitions"]["codes"]
        tags = dict(zip(collect_lane.PARTITION_RANGE_TAGS, (codes[1], codes[3]), strict=True))
        plain, rebuilds = {"rebuild_branches": lambda *_: {}}, {
            "rebuild_branches": lambda *_: {table: "rebuild-x"}, "publish_rebuilds": lambda *_: [{"published": {"table": table}}]}
        for patched in (plain, rebuilds):
            instance = dagster.DagsterInstance.ephemeral()
            run, *_ = ran_through_its_contract(job, lambda *a, **k: ran("changed", committed=[table]), instance=instance,
                                               tags=tags, patched=patched)
            self.assertTrue(run.success)
            self.assertEqual([each for each in codes if module.alerts.settled(instance, key, each)], codes[1:4])
            self.assertEqual({module.version_of(module.sido_partitions.latest(instance, key, each)) for each in codes[1:4]}, {"7"})
        for refused in (codes[2:3], codes[1:4]):
            instance = dagster.DagsterInstance.ephemeral()
            summary = {"held": [{"sido": each, "why": f"{each} breaks a rule"} for each in refused]}
            run, _, calls = ran_through_its_contract(job, lambda *a, said=summary, **k: ran(
                "changed", committed=[table], summary=said), instance=instance, tags=tags, patched=plain)
            self.assertFalse(run.success)
            built = [each for each in codes[1:4] if each not in refused]
            self.assertEqual([step for step, _ in calls], ["judged", "published"] if built else [])
            self.assertEqual([each for each in codes if module.alerts.settled(instance, key, each)], built)
            self.assertEqual([each for each in codes[1:4] if not self.passed(instance, key, module.NOT_STOPPED, each)], refused,
                             "a tick asks for no 시도 a rule refused")
            named = [event.asset_check_evaluation_data.metadata[module.findings.NAMES].value for event in run.all_events
                     if event.event_type_value == "ASSET_CHECK_EVALUATION"
                     and event.asset_check_evaluation_data.check_name == module.findings.LOAD_CLEAN]
            self.assertEqual(named, [f"시도 {codes[2]}"] if built else [])

    def passed(self, instance, key, check, sido):
        """Whether check `check` of table `key` last passed for `sido`."""
        from dagster._core.event_api import PartitionKeyFilter

        [record] = instance.event_log_storage.get_asset_check_execution_history(
            dagster.AssetCheckKey(key, check), limit=1, partition_filter=PartitionKeyFilter(key=sido))
        return record.event.dagster_event.event_specific_data.passed

    def test_a_refused_load_is_discarded_whole_and_nothing_reads_or_compares_with_it(self):
        module, _ = load()
        instance = dagster.DagsterInstance.ephemeral()
        first = self.run_load("changed", lambda table: (True, "ERROR", {"rows": 100}), instance)
        for snapshot in ("8", "9"):
            refused = self.run_load("changed", lambda table: (not table.endswith("attempt"), "ERROR", {"rows": 3}), instance,
                                    snapshot)
            self.assertFalse(refused.success)
            self.assertEqual([step for step, _ in self.calls], ["judged", "discarded"])
            self.assertEqual(self.shown(instance), ({"7"}, {first.run_id}))
        # The run's alarm says which rule of which table held it back.
        told = module.alerts.refused(instance, instance.get_run_by_id(refused.run_id))
        self.assertRegex(told, r"^ · not published: silver\.\w+attempt contract_\w+: ")
        self.assertEqual(module.alerts.refused(instance, instance.get_run_by_id(first.run_id)), "")
        pairs = [(table, "contract_rows_by_sido") for table in self.tables()]
        self.assertEqual(module.latest_evaluations(instance)(pairs), {pair: (True, {"rows": 100}) for pair in pairs},
                         "the next load is held to the published version")

    def test_a_load_that_says_it_changed_and_names_no_table_fails_and_one_that_had_nothing_to_write_says_so(self):
        for word, success, judged in (("changed", False, []), ("unchanged", True, [("judged", None)])):
            run, _, calls = ran_through_its_contract(self.LOAD, lambda *a, word=word, **k: ran(word))
            self.assertEqual((run.success, calls), (success, judged), word)

    def test_a_standing_failure_of_a_table_the_run_did_not_write_holds_back_none_it_did(self):
        module, _ = load()
        instance = dagster.DagsterInstance.ephemeral()
        wrote, left = self.tables()[:1], self.tables()[1]
        run, _, calls = ran_through_its_contract(
            self.LOAD, lambda *a, **k: ran("changed", committed=wrote), lambda table: (table != left, "ERROR", {}), instance)
        self.assertFalse(run.success)
        self.assertEqual([step for step, _ in calls], ["judged", "published"])
        self.assertEqual(module.version_of(instance.get_latest_materialization_event(module.table_key(wrote[0]))), "7")

    def test_an_approved_run_may_build_its_current_tables_where_it_publishes(self):
        _, collect_lane = load()
        self.assertTrue(self.run_load("changed", passes, tags={collect_lane.APPROVED_TAG: "ok"}).success)
        self.assertEqual(self.calls.count(("first build", "ok")), 2, "its checks and its publish choose the same rows")

    def test_a_publish_that_met_a_passing_failure_is_asked_again_and_a_warning_holds_nothing(self):
        _, collect_lane = load(step_retry=RETRY_AT_ONCE)
        instance, answers = dagster.DagsterInstance.ephemeral(), []

        def once_more(passed):
            answers.append(passed)
            if len(answers) == 1:
                raise collect_lane.RunFailed("lakehouse-candidate-publish failed with code 1")
            return []  # the first attempt's commit landed, so this one has nothing left to publish

        result = self.run_load("changed", lambda table: (False, "WARN", {}), instance, settled=once_more,
                               step_retry=RETRY_AT_ONCE)
        self.assertTrue(result.success)
        self.assertEqual(answers, [True, True])
        self.assertEqual(self.shown(instance), ({"7"}, {result.run_id}))

    def test_a_check_its_task_is_too_small_for_is_not_asked_again_in_it(self):
        _, collect_lane = load(step_retry=RETRY_AT_ONCE)

        def too_small(_table):
            raise collect_lane.exited("lakehouse-query", 137)

        self.assertFalse(self.run_load("changed", too_small, step_retry=RETRY_AT_ONCE).success)
        self.assertEqual([step for step, _ in self.calls], ["judged"])

    def test_what_a_failed_attempt_left_on_the_candidates_is_judged_when_the_next_has_nothing_to_add(self):
        _, collect_lane = load(step_retry=RETRY_AT_ONCE)
        instance, attempts = dagster.DagsterInstance.ephemeral(), []

        def cut_after_its_commit(*_args, **_kwargs):
            attempts.append(1)
            if len(attempts) == 1:
                raise collect_lane.RunFailed("the catalog did not answer")
            return ran("unchanged")

        table = self.tables()[0]
        result, _, calls = ran_through_its_contract(
            self.LOAD, cut_after_its_commit, instance=instance, step_retry=RETRY_AT_ONCE,
            settled=lambda passed: [{"published": {"table": each, "head": 11}} for each in self.tables()])
        self.assertTrue(result.success)
        self.assertEqual([step for step, _ in calls], ["judged", "published"], table)
        self.assertEqual(self.shown(instance), ({"11"}, {result.run_id}))

    def loaded_with(self, found):
        """(the run of a load whose summary reports `found`, its contract step's calls, its instance)."""
        module, _ = load()
        instance = dagster.DagsterInstance.ephemeral()
        result = ran("changed", committed=self.tables())
        summary = {module.findings.SUMMARY_KEY: found}
        said = [dagster.MaterializeResult(asset_key=each.asset_key, metadata={
            **each.metadata, "summary": dagster.MetadataValue.json(summary)}) for each in result["report"].record.get_results()]
        record = mock.Mock(get_results=lambda **_named: said)
        result["report"] = result["report"]._replace(record=record, summary=summary)
        run, _, calls = ran_through_its_contract(self.LOAD, lambda *a, **k: result, instance=instance)
        return run, calls, instance

    def test_a_load_that_left_a_file_out_publishes_the_rest_and_ends_failed(self):
        # Coordinator 2026-12-22: one bad file stopped every file of its lane.
        module, _ = load()
        run, calls, instance = self.loaded_with({"to_see": {"a_file": ["not loaded"]}, "late": {}})
        self.assertFalse(run.success)
        self.assertEqual([step for step, _ in calls], ["judged", "published"])
        self.assertEqual(self.shown(instance), ({"7"}, {run.run_id}))
        clean = [event.asset_check_evaluation_data for event in run.all_events
                 if event.event_type_value == "ASSET_CHECK_EVALUATION"
                 and event.asset_check_evaluation_data.check_name == module.findings.LOAD_CLEAN]
        self.assertEqual([(each.passed, each.metadata["names"].value) for each in clean], [(False, "a_file")])

    def test_the_gate_that_refused_one_file_holds_back_no_other_table(self):
        # The gate's check is the load step's and blocks, so its refusal of the station file kept the contract step from
        # publishing the fourteen other tables of the lane. One that refused rows that did load still does.
        module, collect_lane = load()
        lane, gate = "data_go_kr_file_data", "data_go_kr_file_shrink"
        tables = [table for table in collect_lane.lakekeeper_declaration()["lanes"][lane]["write"]
                  if not table.endswith("__current")]
        station = {"railway_station": ["a.csv: not loaded: 185 rows"]}
        for left_out, judged, settled, severity in (
                (station, {"file": "railway_station"}, ["judged", "published"], "WARN"),
                (station, {"export": "loaded.json"}, [], "ERROR"), ({}, {"file": "railway_station"}, [], "ERROR")):
            with self.subTest(left_out=left_out, judged=judged):
                refused = dagster.AssetCheckResult(asset_key=module.table_key("silver.railway_station"), check_name=gate,
                                                   passed=False, metadata=judged)
                result = ran("changed", committed=tables, summary={module.findings.SUMMARY_KEY: {"to_see": left_out, "late": {}}})
                said = [*result["report"].record.get_results(), refused]
                result["report"] = result["report"]._replace(record=mock.Mock(get_results=lambda said=said, **_named: said))
                run, _, calls = ran_through_its_contract(lane, lambda *a, result=result, **k: result,
                                                         patched={"rebuild_branches": lambda *_: {}})
                self.assertFalse(run.success, "a file left out is an incident")
                self.assertEqual([step for step, _ in calls], settled)
                failed = [each for each in run.get_asset_check_evaluations() if not each.passed]
                self.assertEqual([each.severity.value for each in failed if (each.asset_key, each.check_name) == (
                    refused.asset_key, gate)], [severity])
                self.assertEqual([each.metadata["readers"].value for each in failed if each.check_name == module.findings.LOAD_CLEAN],
                                 [module.findings.KEPT] if settled else [])

    def test_a_load_that_only_came_late_ends_well_and_says_so(self):
        # Coordinator 2026-12-26: late since before the pause began is no doing of the pause.
        module, _ = load()
        late = {"a_source": {"objects": 1, "since": "2099-01-01T00:00:00Z"}}
        since = datetime.datetime(2099, 1, 1, tzinfo=datetime.UTC).timestamp()
        for pause, passed in ((None, False), ((since + 1, "paused"), False), ((since, "paused"), True)):
            with mock.patch.object(module.data_status, "pause", return_value=pause):
                run, calls, _ = self.loaded_with({"to_see": {}, "late": late})
            self.assertTrue(run.success)
            self.assertEqual([step for step, _ in calls], ["judged", "published"])
            [on_time] = [each for each in run.get_asset_check_evaluations()
                         if each.check_name == module.findings.LOAD_ON_TIME]
            self.assertEqual((on_time.passed, on_time.severity.value), (passed, "WARN"))

    def test_a_load_that_left_more_cells_without_a_value_publishes_and_says_so(self):
        module, _ = load()
        instance = dagster.DagsterInstance.ephemeral()

        def warned(unread):
            account = {"unread_values": {"provider_file_size": {"written": 100, "unread": unread}}}
            result = ran("changed", committed=self.tables())
            said = [dagster.MaterializeResult(asset_key=each.asset_key, metadata={**each.metadata, module.ROW_ACCOUNT: account})
                    for each in result["report"].record.get_results()]
            result["report"] = result["report"]._replace(record=mock.Mock(get_results=lambda **_named: said))
            run, _, calls = ran_through_its_contract(self.LOAD, lambda *a, **k: result, instance=instance)
            self.assertEqual((run.success, [step for step, _ in calls]), (True, ["judged", "published"]))
            [read] = [each for each in run.get_asset_check_evaluations() if each.check_name == module.findings.VALUES_READ]
            return not read.passed

        self.assertEqual([warned(2), warned(3), warned(40)], [False, False, True])

    def test_a_sale_day_the_court_load_missed_is_told_and_its_tables_are_published(self):
        module, collect_lane = load()
        job, days, names = "court_auction_silver", module.court_sale_days, module.findings.NAMES
        tables = collect_lane.judged_tables(job, collect_lane.contract()["collect"]["lanes"][job])
        run, _, calls = ran_through_its_contract(job, lambda *a, **k: ran("changed", committed=tables), beside=[
            (days.SCHEDULE, days.CHECK, False, "WARN", {names: "2099-01-06"})])
        self.assertEqual((run.success, [step for step, _ in calls]), (True, ["judged", "published"]))
        [told] = [each for each in run.get_asset_check_evaluations() if each.check_name == days.CHECK]
        self.assertEqual((told.passed, told.severity.value, told.metadata[names].value), (False, "WARN", "2099-01-06"))
        self.assertIn(told.asset_check_key, module.alerts.alarmed_checks(module.defs.get_repository_def().asset_graph))

    def test_a_table_s_row_account_is_this_run_s_commits_of_it(self):
        # W121g, coordinator 2026-12-16: the rows check holds a table to what this run's commits said became of the
        # rows they read (the shared commit's row_account on its materialization); a table the run did not commit,
        # or committed in another run, has nothing to explain: {}.
        module, _ = load()
        account = {"unit": "rows", "property": "pnu", "whole": False, "from_empty": False,
                   "groups": {"99": {"read": 3, "dropped": {"unresolved_pnu": 1}, "replaced": 0}}}
        events = {module.table_key(table): mock.Mock(asset_materialization=dagster.AssetMaterialization(
            asset_key=module.table_key(table),
            metadata={module.ROW_ACCOUNT: account, module.SNAPSHOT_ID: "5", module.alerts.CANDIDATE: run}))
            for table, run in (("silver.mine", "run-1"), ("silver.earlier", "run-0"))}
        instance = mock.Mock(get_latest_materialization_event=events.get)
        self.assertEqual(module.row_accounts(instance, ["silver.mine", "silver.earlier", "silver.never"], "run-1"),
                         {"silver.mine": account, "silver.earlier": {}, "silver.never": {}})

    def test_a_load_that_wrote_nothing_judges_what_no_run_has(self):
        # 2026-12-27: a run published rows without its contract step, and no later run judged them until they changed.
        instance = dagster.DagsterInstance.ephemeral()

        def at(snapshot, passed=True):
            return lambda table: (passed, "ERROR", {"snapshot_id": snapshot, "rules": "r"})

        self.assertTrue(self.evaluations(self.run_load("changed", at("7"), instance)))
        same = self.run_load("unchanged", at("7"), instance)
        self.assertEqual((same.success, self.evaluations(same)), (True, {}))
        self.assertEqual(self.calls, [("judged", None)], "what readers read, and nothing to publish")

        wrong = self.run_load("unchanged", at("8", passed=False), instance)
        self.assertFalse(wrong.success)
        self.assertEqual(set(self.evaluations(wrong).values()), {False})
        # The run that found it is the one that fails.
        self.assertTrue(self.run_load("unchanged", at("8", passed=False), instance).success)


# A fake files command under Dagster Pipes: the step names no check (no extras), and it reports one materialization
# whose summary has each file of FILE_IDS, as collect::lane::files does through pipes::outcome.
FILES_PUBLISHER = r"""
import base64, json, os, sys, zlib


def param(name):
    return json.loads(zlib.decompress(base64.b64decode(os.environ[name])))


context = param("DAGSTER_PIPES_CONTEXT")
context = json.loads(open(context["path"], encoding="utf-8").read()) if "path" in context else context["data"]
assert not context["extras"], context["extras"]
files = os.environ[os.environ["FAKE_PREFIX"] + "_FILE_IDS"].split(",")
summary = {"files": {file: {"status": "succeeded", "object_key": "bronze/source=x__one/" + file,
                             "checksum_sha256": "sha-" + file} for file in files},
           "measured": {"failed": 0}}


def message(method, params):
    return json.dumps({"__dagster_pipes_version": "0.1", "method": method, "params": params})


entries = {"outcome": "changed", "summary": summary}
lines = [message("opened", {"extras": {}})]
for key in context["asset_keys"]:
    lines.append(message("report_asset_materialization", {
        "asset_key": key, "data_version": None,
        "metadata": {name: {"raw_value": value, "type": "__infer__"} for name, value in entries.items()}}))
lines.append(message("closed", {}))
with open(param("DAGSTER_PIPES_MESSAGES")["path"], "a", encoding="utf-8") as out:
    out.write("".join(line + "\n" for line in lines))
print("foundation-job-outcome changed")
"""

@unittest.skipIf(dagster is None, "Dagster is not installed here")
class FilesAreTheLanesPartitions(Ticks):
    """Replacing the JobBus's lease and attempts: a lane with `files` adds its
    plan's provider files as dynamic partitions at its beat, its files' job starts one run for each new one, the run
    records each file as its partition with its Bronze object and fails for a failed file after it recorded the
    others, and Dagster's run retries run it again."""

    JOB = "building_register_titles_collect"

    def definition(self, module, name):
        return next(definition for definition in module.defs.assets if getattr(definition, "node_def", None)
                    and definition.node_def.name == name)

    def test_the_lane_s_files_are_one_asset_with_a_partition_per_file_started_once_each(self):
        module, collect_lane = load()
        platform = collect_lane.contract()
        lane = platform["collect"]["lanes"][self.JOB]
        files = self.definition(module, f"{self.JOB}_files")
        key = dagster.AssetKey(["collect", self.JOB, "files"])
        self.assertEqual(files.partitions_def, dagster.DynamicPartitionsDefinition(name=f"{self.JOB}_files"))
        self.assertEqual(files.backfill_policy, dagster.BackfillPolicy.single_run())
        self.assertIsNone(files.specs_by_key[key].automation_condition, "its job's")
        self.assertEqual({dep.asset_key for dep in files.specs_by_key[key].deps}, {dagster.AssetKey(["collect", self.JOB])})
        # The lane's pool: the plan run and a files run of the lane never run at once.
        self.assertEqual(files.node_def.pool, collect_lane.pool(self.JOB, lane))
        # A job's condition asks for a run per new file, with the job's tags.
        job = next(job for job in module.defs.jobs if job.name == f"{self.JOB}_files_job")
        self.assertIsNotNone(job.automation_condition)
        self.assertEqual(job.run_tags, collect_lane.files_run_tags(platform, self.JOB, lane))
        self.assertFalse([tag for tag in job.run_tags if "retr" in tag], "its step has the lanes' one retry")
        self.assertEqual(job.run_tags[collect_lane.PRIORITY_TAG], "-1", "a plan of the pool goes before a file")

    def test_a_lane_whose_plan_gives_its_task_many_files_runs_them_in_runs_of_that_many(self):
        # W123o: one file a run spent ~86% of 195 s on starts and stops (run 7cae805b); the RAON lane's sensor emits
        # backfills, whose runs follow the asset's multi_run policy and carry the sensor's tags (dagster 1.13.27).
        module, collect_lane = load()
        platform = collect_lane.contract()
        job = "vworld_dataset_sweep"
        lane = platform["collect"]["lanes"][job]
        per_run = lane["files"]["task"]["files_per_run"]
        files = self.definition(module, f"{job}_files")
        self.assertEqual(files.backfill_policy, dagster.BackfillPolicy.multi_run(max_partitions_per_run=per_run))
        sensor = next(sensor for sensor in module.defs.get_repository_def().sensor_defs
                      if sensor.name == f"{job}_files_automation")
        self.assertTrue(sensor.emit_backfills)
        self.assertEqual(sensor.run_tags, collect_lane.files_run_tags(platform, job, lane))

    def plan(self, files, instance):
        module, collect_lane = load()
        report = collect_lane.Report(outcome="unchanged", summary={"job": self.JOB, "files": files})

        def collect(*args, **kwargs):
            return {"outcome": "unchanged", "state_read": None, "state_written": None, "seconds": 1.0,
                    "report": report}

        with mock.patch.object(collect_lane, "collect", collect), fake_boto3():
            result = dagster.materialize([self.definition(module, self.JOB)], instance=instance, raise_on_error=False)
        versions = {event.asset_key.to_user_string(): (event.materialization.tags or {}).get("dagster/data_version")
                    for event in result.get_asset_materialization_events()}
        return result, versions[f"collect/{self.JOB}"]

    def test_the_plan_adds_only_new_files_and_changes_only_when_it_did(self):
        instance = dagster.DagsterInstance.ephemeral()
        first, first_version = self.plan(["F1", "F2"], instance)
        self.assertTrue(first.success)
        self.assertEqual(instance.get_dynamic_partitions(f"{self.JOB}_files"), ["F1", "F2"])
        second, second_version = self.plan(["F2", "F1", "F3"], instance)
        self.assertEqual(instance.get_dynamic_partitions(f"{self.JOB}_files"), ["F1", "F2", "F3"])
        self.assertEqual(second_version, second.run_id, "a new file: a new version")
        third, third_version = self.plan(["F1", "F2", "F3"], instance)
        self.assertEqual(third_version, second.run_id, "no new file: the version stays")
        self.assertNotEqual(first_version, second_version)

    def test_a_run_records_each_file_and_fails_for_a_failed_one_after_the_others(self):
        module, collect_lane = load()
        instance = dagster.DagsterInstance.ephemeral()
        instance.add_dynamic_partitions(f"{self.JOB}_files", ["F1", "F2", "F3"])
        asked = {}
        summary = {"files": {
            "F1": {"status": "succeeded", "object_key": "bronze/x/F1.zip", "size_bytes": 9, "checksum_sha256": "c1"},
            "F2": {"status": "skipped_existing", "object_key": "bronze/x/F2.zip", "size_bytes": 8,
                   "checksum_sha256": "c2"},
            "F3": {"status": "failed", "error": "provider 500"}}, "measured": {"failed": 0}}

        def collect(*args, files=None, **kwargs):
            asked["files"] = files
            return {"outcome": "changed", "state_read": None, "state_written": None, "seconds": 1.0,
                    "report": collect_lane.Report(outcome="changed", summary=summary)}

        files = self.definition(module, f"{self.JOB}_files")
        with mock.patch.object(collect_lane, "collect", collect), fake_boto3():
            result = dagster.materialize([files], instance=instance, raise_on_error=False,
                                         tags={"dagster/asset_partition_range_start": "F1",
                                               "dagster/asset_partition_range_end": "F3"})
        self.assertFalse(result.success)
        self.assertEqual(asked["files"], ["F1", "F2", "F3"])
        key = dagster.AssetKey(["collect", self.JOB, "files"])
        status = instance.get_status_by_partition(key, ["F1", "F2", "F3"], files.partitions_def)
        self.assertEqual({file: value.value for file, value in status.items()},
                         {"F1": "MATERIALIZED", "F2": "MATERIALIZED", "F3": "FAILED"})
        versions = {record.partition_key: record.asset_materialization.tags["dagster/data_version"]
                    for record in instance.fetch_materializations(dagster.AssetRecordsFilter(asset_key=key), limit=5).records}
        expected = module.files_version({"F1": summary["files"]["F1"], "F2": summary["files"]["F2"]}).value
        self.assertEqual(versions, {"F1": expected, "F2": expected}, "the files that landed, at their checksums' digest")

    def test_a_load_reads_the_sources_it_is_granted_of_a_files_lane_and_not_all_its_files(self):
        module, collect_lane = load()
        lanes = collect_lane.contract()["collect"]["lanes"]
        graph = module.defs.get_repository_def().asset_graph
        files = {module.files_key(job_id) for job_id, lane in lanes.items() if "files" in lane}
        landed = {source for lane in lanes.values() if "files" in lane for source in collect_lane.bronze_written(lane)}
        for source in landed:
            parents = set(graph.get(module.bronze_key(source)).parent_keys)
            self.assertTrue(parents and parents <= files, source)
        read = set()
        for each in module.defs.assets:
            name = getattr(getattr(each, "node_def", None), "name", None)
            if name not in lanes or not collect_lane.started_by_inputs(lanes[name]):
                continue
            deps = {dep.asset_key for spec in each.specs for dep in spec.deps}
            self.assertFalse(deps & files, name)
            sources = {f"bronze/source={key.path[1]}/" for key in deps if key.path[0] == module.BRONZE}
            for source in sources:
                self.assertTrue(source.startswith(tuple(lanes[name]["read_prefixes"])), (name, source))
            read |= sources
        self.assertTrue(read)

    def test_a_source_s_files_start_its_loads_alone_once_the_files_run_has_ended(self):
        module, _ = load()
        instance, state, asked = dagster.DagsterInstance.ephemeral(), {}, []
        files, one, other = (module.files_key("x_sweep"), module.bronze_key("bronze/source=x__one"),
                             module.bronze_key("bronze/source=x__other"))
        landed = {"F1": {"checksum_sha256": "c1", "object_key": "bronze/source=x__one/F1--sha256-c1.zip"}}
        loads = {name: dagster.AssetKey(name) for name in ("of_one", "of_other")}

        def load_of(name, source):
            @dagster.asset(name=name, deps=[source], automation_condition=module.starts.load(
                {}, [loads[name]], step=True, own_sensor=True, floor=None, receives=True))
            def table():
                pass
            return table

        def ask():
            result = dagster.evaluate_automation_conditions(
                defs=dagster.Definitions(assets=assets), instance=instance, cursor=state.get("cursor"),
                asset_selection=dagster.AssetSelection.assets(*loads.values()))
            state["cursor"] = result.cursor
            asked.append([name for name, key in loads.items() if result.get_num_requested(key)])

        @dagster.asset(key=files, partitions_def=dagster.DynamicPartitionsDefinition(name="x_sweep_files"))
        def received(context):
            for each in module.bronze_landed(landed):
                context.log_event(each)
            ask()

        assets = [received, dagster.AssetSpec(one, deps=[files]), dagster.AssetSpec(other, deps=[files]),
                  load_of("of_one", one), load_of("of_other", other)]
        instance.add_dynamic_partitions("x_sweep_files", ["F1"])
        ask()
        ask()
        for _ in range(2):  # the second run lands the same file again
            self.assertTrue(dagster.materialize(assets, selection=[files], instance=instance, partition_key="F1").success)
            ask()
            ask()
        # New loads start; the files' run in progress holds; its end starts the load of its source alone, once.
        self.assertEqual(asked, [["of_one", "of_other"], [], [], ["of_one"], [], [], [], []])

    def test_new_files_start_once_and_a_failed_one_is_not_started_again(self):
        module, _ = load()
        instance, job, asked = dagster.DagsterInstance.ephemeral(), f"{self.JOB}_files_job", []
        state = {"instance": instance}
        instance.report_runless_asset_event(dagster.AssetMaterialization(dagster.AssetKey(["collect", self.JOB])))
        for added in (["F1", "F2"], [], ["F3"], []):
            if added:
                instance.add_dynamic_partitions(f"{self.JOB}_files", added)
            asked.append(sorted(self.tick(state, module, [], jobs=[job]).get(job, [])))
        self.assertEqual(asked, [["F1", "F2"], [], ["F3"], []])

    def test_under_pipes_the_files_command_s_summary_records_each_file(self):
        import test_aws_collect_lane as plain

        module, collect_lane = load()
        lane = collect_lane.contract()["collect"]["lanes"][self.JOB]
        instance = dagster.DagsterInstance.ephemeral()
        instance.add_dynamic_partitions(f"{self.JOB}_files", ["F1", "F2"])
        real = collect_lane.collect
        with tempfile.TemporaryDirectory() as scratch:
            fake = pathlib.Path(scratch) / "publisher.py"
            fake.write_text(FILES_PUBLISHER, encoding="utf-8")

            def collect(job_id, run_id, secrets, parameters, vendor, log, launch, files=None):
                return real(job_id, run_id, plain.secrets_for(*lane["secrets"]), plain.Parameters({}), plain.Vendor(), log, launch,
                            program=[sys.executable, str(fake)], store_factory=lambda credentials: plain.Store({}),
                            files=files)

            with mock.patch.object(collect_lane, "collect", collect), \
                    fake_boto3(), \
                    mock.patch.dict(os.environ, {"FAKE_PREFIX": lane["env_prefix"]}):
                result = dagster.materialize([self.definition(module, f"{self.JOB}_files")], instance=instance,
                                             raise_on_error=False,
                                             tags={"dagster/asset_partition_range_start": "F1",
                                                   "dagster/asset_partition_range_end": "F2"})
        self.assertTrue(result.success)
        key = dagster.AssetKey(["collect", self.JOB, "files"])
        versions = {record.partition_key: record.asset_materialization.tags["dagster/data_version"]
                    for record in instance.fetch_materializations(dagster.AssetRecordsFilter(asset_key=key), limit=5).records}
        expected = module.files_version({file: {"checksum_sha256": "sha-" + file} for file in ("F1", "F2")}).value
        self.assertEqual(versions, {"F1": expected, "F2": expected})
        metadata = {record.partition_key: record.asset_materialization.metadata["checksum_sha256"].value
                    for record in instance.fetch_materializations(dagster.AssetRecordsFilter(asset_key=key), limit=5).records}
        self.assertEqual(metadata, {"F1": "sha-F1", "F2": "sha-F2"}, "each file's own checksum is its metadata")


@unittest.skipIf(dagster is None, "Dagster is not installed here")
class TheSweepIsHeldToWhatBronzeLacks(Ticks):
    """On AWS (the host's "listed but not in Bronze" page left with its sweep, #1949): the V-World
    sweep's plan has the blocking check `unfetched`, which fails when a source lacks in Bronze a listed file older than
    the contract's bound, so the plan's run fails and the run failure alarm reports it; the plan's files are added
    first, and the check does not hold back the files' start (starts.once waits for no check). Incident it prevents:
    2026-10-09..11-11 49 listed archives never reached Bronze and nothing rang."""

    JOB = "vworld_dataset_sweep"

    def asset(self, module):
        return next(definition for definition in module.defs.assets if getattr(definition, "node_def", None)
                    and definition.node_def.name == self.JOB)

    def plan(self, summary, known=(), tags=None, instance=None, step_retry=ONE_ATTEMPT):
        module, collect_lane = load(step_retry=step_retry)
        asset = self.asset(module)
        instance = instance or dagster.DagsterInstance.ephemeral()
        instance.add_dynamic_partitions(f"{self.JOB}_files", list(known))
        report = collect_lane.Report(outcome="unchanged", summary=summary)

        def collect(*args, **kwargs):
            return {"outcome": "unchanged", "state_read": None, "state_written": None, "seconds": 1.0,
                    "report": report}

        with mock.patch.object(collect_lane, "collect", collect), fake_boto3():
            result = dagster.materialize([asset], instance=instance, raise_on_error=False, tags=tags)
        checks = {event.asset_check_evaluation_data.check_name: event.asset_check_evaluation_data
                  for event in result.all_events if event.event_type_value == "ASSET_CHECK_EVALUATION"}
        return result, instance, checks, module

    def test_an_attended_backlog_widens_the_pool_until_the_lane_s_runs_drain(self):
        """W123n (coordinator 2026-12-04): the attended run of the RAON backlog gives it the contract's measured width,
        and the lane's last files run sets the pool back, so the width cannot outlive the backlog."""
        from dagster._core.storage.dagster_run import DagsterRun
        from dagster._core.test_utils import instance_for_test

        _, collect_lane = load()
        lane = collect_lane.contract()["collect"]["lanes"][self.JOB]
        pool = collect_lane.pool(self.JOB, lane)
        width = lane["files"]["task"]["backlog_width"]
        with instance_for_test() as instance:
            def explicit():
                return {limit.name: limit.limit for limit in instance.event_log_storage.get_pool_limits()
                        if not limit.from_default}

            daily, _, _, _ = self.plan({"files": [], "task_files": ["R0"], "unfetched": {}}, instance=instance)
            self.assertTrue(daily.success)
            self.assertNotIn(pool, explicit(), "a plan run nobody attends keeps one at a time")
            result, _, _, module = self.plan({"files": [], "task_files": ["R1", "R2"], "unfetched": {}},
                                             tags={"perfectory-platform/max-task-files": "600"}, instance=instance)
            self.assertTrue(result.success)
            self.assertEqual(explicit().get(pool), width)
            self.assertEqual(instance.get_run_by_id(result.run_id).tags["perfectory-platform/backlog-width"],
                             f"{pool}={width}")
            running = DagsterRun(job_name="__ASSET_JOB", run_id="running-file", status=dagster.DagsterRunStatus.STARTED,
                                 tags={collect_lane.LANE_TAG: self.JOB})
            instance.add_run(running)
            logged = []
            module.restore_width(instance, self.JOB, lane, "ending-file", logged.append)
            self.assertEqual(explicit().get(pool), width, "another file still runs: the backlog has not drained")
            instance.delete_run("running-file")
            # W123o: the backfill is still REQUESTED when its own last run ends; waiting on it kept the width after the
            # backlog (backfill spgrlvvq, 2026-12-04).
            from dagster._core.execution.backfill import BulkActionStatus, PartitionBackfill
            instance.add_backfill(PartitionBackfill(
                backfill_id="files-backfill", status=BulkActionStatus.REQUESTED, from_failure=False, tags={},
                backfill_timestamp=0.0, asset_selection=[dagster.AssetKey(["collect", self.JOB, "files"])],
                serialized_asset_backfill_data="{}"))
            module.restore_width(instance, self.JOB, lane, "ending-file", logged.append)
            self.assertNotIn(pool, explicit(), "the lane's last run sets the pool back to the default")
            self.assertEqual(len(logged), 1)
            # The files run's own end does it, a failed one too (its step's finally).
            instance.event_log_storage.set_concurrency_slots(pool, width)
            files = next(definition for definition in module.defs.assets if getattr(definition, "node_def", None)
                         and definition.node_def.name == f"{self.JOB}_files")
            instance.add_dynamic_partitions(f"{self.JOB}_files", ["raon-R1"])

            def cut(*args, **kwargs):
                raise collect_lane.RunFailed("the task was cut")

            with mock.patch.object(module.task_lane, "collect", cut),                     fake_boto3():
                ran = dagster.materialize([files], instance=instance, partition_key="raon-R1", raise_on_error=False)
            self.assertFalse(ran.success)
            self.assertNotIn(pool, explicit())

    def test_the_plan_records_each_new_file_s_endpoint_and_its_files_run_lists_only_those(self):
        """W123n (coordinator 2026-12-04): every RAON file's run listed every V-World endpoint (108 s of its 270 s). The
        plan records the endpoint of each partition it added; a files run looks them up and passes only those."""
        result, instance, _, module = self.plan({"files": ["R1"], "task_files": ["R2"], "unfetched": {},
                                                  "endpoints": {"endpoint-a": ["R1", "R0"], "endpoint-b": ["R2"]}},
                                                 known=["R0"])
        self.assertTrue(result.success)
        [plan] = [event for event in result.get_asset_materialization_events()
                  if event.asset_key.to_user_string() == f"collect/{self.JOB}"]
        self.assertEqual(plan.materialization.metadata["file endpoints"].value,
                         {"endpoint-a": ["R1"], "endpoint-b": ["raon-R2"]}, "only what this plan added, by partition")
        self.assertEqual(module.endpoints_of(instance, self.JOB, ["raon-R2"]), ["endpoint-b"])
        self.assertEqual(module.endpoints_of(instance, self.JOB, ["R1", "raon-R2"]), ["endpoint-a", "endpoint-b"])
        self.assertIsNone(module.endpoints_of(instance, self.JOB, ["R0"]), "a partition no plan named: every endpoint")

    def days_ago(self, days):
        return (datetime.datetime.now(datetime.timezone.utc) - datetime.timedelta(days=days)).date().isoformat()

    @staticmethod
    def source(*files):
        """A source's `unfetched` entry of files (release, listed, bytes, task), as the plan command reports it."""
        dates = [listed for _, listed, _, _ in files]
        return {"files": len(files), "bytes": sum(size for _, _, size, _ in files),
                "oldest_listed": None if None in dates else min(dates),
                "lacking": [{"release": release, "listed": listed, "bytes": size, "task": task}
                            for release, listed, size, task in files]}

    def test_only_a_lane_that_states_a_bound_has_the_blocking_check(self):
        module, collect_lane = load()
        graph = module.defs.resolve_asset_graph()
        unfetched = {key.asset_key.to_user_string() for key in graph.asset_check_keys if key.name == "unfetched"}
        self.assertEqual(unfetched, {f"collect/{self.JOB}"})
        self.assertTrue(next(spec for spec in self.asset(module).check_specs if spec.name == "unfetched").blocking)
        self.assertEqual(collect_lane.unfetched_within_hours(collect_lane.contract()["collect"]["lanes"][self.JOB]), 72)

    def test_a_file_lacking_past_the_bound_fails_the_run_after_the_plan_added_its_files(self):
        result, instance, checks, module = self.plan({"files": ["R1"], "task_files": [], "unfetched": {
            "vworldkr__x": self.source(("R2", self.days_ago(10), 10, False), ("R3", self.days_ago(9), 10, False),
                                       ("R4", self.days_ago(2), 10, False)),
            "vworldkr__y": self.source(("R5", self.days_ago(1), 5, False))}}, step_retry=RETRY_AT_ONCE)
        self.assertFalse(result.success, "the run fails, so the run failure alarm reports it")
        self.assertFalse(checks["unfetched"].passed)
        self.assertEqual(checks["unfetched"].severity, dagster.AssetCheckSeverity.ERROR)
        self.assertEqual(attempts(result), 1, "a retry would find the same files lacking: one failure, one alarm "
                         "(W123n); Dagster retries no failed check, whatever the step's retry")
        self.assertEqual(instance.get_run_by_id(result.run_id).tags.get("dagster/retry_on_asset_or_op_failure"), "false",
                         "nor does a new run: Dagster's run retry passes over it (SSOT item 23)")
        self.assertEqual(checks["unfetched"].metadata["files lacking"].value, 4)
        self.assertEqual(set(checks["unfetched"].metadata["late"].value), {"vworldkr__x"})
        self.assertEqual(instance.get_dynamic_partitions(f"{self.JOB}_files"), ["R1"])
        self.assertIn(f"collect/{self.JOB}",
                      {event.asset_key.to_user_string() for event in result.get_asset_materialization_events()},
                      "the plan is recorded before its check fails the step")
        files = dagster.AssetKey(["collect", self.JOB, "files"])
        started = dagster.evaluate_automation_conditions(defs=module.defs, instance=instance,
                                                         asset_selection=dagster.AssetSelection.assets(files))
        self.assertEqual(sorted(started.get_requested_partitions(files)), ["R1"],
                         "the failed check holds back no file: the backlog still lands")

    def test_an_undated_file_bronze_lacks_counts_as_the_oldest(self):
        result, _, checks, _ = self.plan({"files": [], "task_files": [], "unfetched": {
            "vworldkr__x": self.source(("R1", None, 5, False))}})
        self.assertFalse(result.success)
        self.assertFalse(checks["unfetched"].passed)

    def test_what_is_within_the_bound_or_nothing_lacking_passes(self):
        for unfetched in ({}, {"vworldkr__x": self.source(("R1", self.days_ago(1), 4, False),
                                                            ("R2", self.days_ago(1), 5, False))}):
            result, instance, checks, _ = self.plan({"files": [], "task_files": [], "unfetched": unfetched})
            self.assertTrue(result.success, unfetched)
            self.assertTrue(checks["unfetched"].passed, unfetched)
            self.assertNotIn("dagster/retry_on_asset_or_op_failure", instance.get_run_by_id(result.run_id).tags)

    def test_the_files_a_run_takes_are_that_runs(self):
        """W123m: the RAON backlog an attended run was collecting failed every daily plan. A file the plan added (the
        files' automation starts it) or a run not yet finished is materializing is that run's, whose failure alarms."""
        old = self.days_ago(30)
        in_flight = dagster.AssetPartitionStatus.IN_PROGRESS
        status = mock.patch.object(dagster.DagsterInstance, "get_status_by_partition",
                                   lambda self, key, keys, partitions: {"raon-R2": in_flight} if "raon-R2" in keys else {})
        with status:
            result, instance, checks, _ = self.plan({"files": ["R1"], "task_files": [], "unfetched": {
                "vworldkr__x": self.source(("R1", old, 10, False), ("R2", old, 7, True))}}, known=["raon-R2"])
        self.assertTrue(result.success)
        self.assertTrue(checks["unfetched"].passed)
        self.assertEqual(checks["unfetched"].metadata["fetching"].value, 2)
        self.assertEqual(checks["unfetched"].metadata["files lacking"].value, 2)

    def test_a_file_planned_before_that_no_run_is_fetching_counts(self):
        """A partition a run failed twice is started again only by hand (the files job): the plan takes it again but
        adds no partition, so nothing fetches it and the check counts it (the 2026-10 incident's class)."""
        result, _, checks, _ = self.plan({"files": ["R1"], "task_files": [], "unfetched": {
            "vworldkr__x": self.source(("R1", self.days_ago(30), 10, False))}}, known=["R1"])
        self.assertFalse(result.success)
        self.assertEqual(set(checks["unfetched"].metadata["late"].value), {"vworldkr__x"})

    def test_a_plan_that_reports_no_unfetched_fails_it(self):
        result, _, checks, _ = self.plan({"files": [], "task_files": []})
        self.assertFalse(result.success, "what the plan cannot see is late")
        self.assertFalse(checks["unfetched"].passed)

    def test_a_plan_not_ready_leaves_it_unjudged(self):
        module, collect_lane = load()

        def not_ready(*args, **kwargs):
            raise collect_lane.NotReady("the ledger awaits its import")

        asset = self.asset(module)
        with mock.patch.object(collect_lane, "collect", not_ready), fake_boto3():
            result = dagster.materialize([asset], instance=dagster.DagsterInstance.ephemeral(), raise_on_error=False)
        checks = {event.asset_check_evaluation_data.check_name: event.asset_check_evaluation_data
                  for event in result.all_events if event.event_type_value == "ASSET_CHECK_EVALUATION"}
        self.assertTrue(result.success)
        self.assertEqual(checks["unfetched"].severity, dagster.AssetCheckSeverity.WARN)

if __name__ == "__main__":
    unittest.main()
