"""The AWS code location makes one asset and one automation sensor per lane, starts a lane only at its beat and
never while it runs, and reports what a run did as Dagster's own events (ADR-0623 §1 and §4;
foundation_dagster/lanes.py).

In process with Dagster 1.13 (skipped where Dagster is not installed), collect_lane.collect replaced:
- a lane is an asset `collect/<job>` with the checks `ready` and `collected`, and its sensor carries the lane's
  run tags; a handoff lane is defined only while its job is off on the host;
- a run whose command ran materializes the asset, at a new data version (the run's id) when it wrote something
  and at the asset's previous one when not; a lane not ready before its command fails `ready` and materializes
  nothing, one whose command said so materializes at the previous version; a failed run records `collected` failed
  and fails;
- a source that drops what ended has `source_read/<job>` with a FreshnessPolicy at its landed bound, and the run
  materializes it when it read the source to the end;
- every lane has one start condition: a new or missing asset starts on its first evaluation with no hand start (W109f), a collector then once per beat's tick and a load once per change of its inputs' data version, never on a materialization at the same version;
- a lane the contract pauses has no asset, no sensor and no read check;
- under Dagster's PipesSubprocessClient: test_dagster_aws_pipes.py;
- one run of a lane at a time, however it was started, and every lane at once: each lane's
  op is in its own pool, the AWS instance config gives a pool one slot and the queue no tag limit, and Dagster's own
  dequeue holds a lane's second run (its sensor's, its job's, the asset graph's) while another lane's run starts;
  the queue's limit is the contract's formula and every lane fits under it.

The lane behaviour is tested with the contract's pauses cleared: a pause is a state of the contract, not
of what a running lane does.
"""

import datetime
import importlib
import json
import os
import pathlib
import re
import sys
import tempfile
import unittest
from unittest import mock

try:
    import dagster
except ImportError:  # pragma: no cover - CI installs it
    dagster = None

AWS = pathlib.Path(__file__).resolve().parents[1] / "foundation_dagster"
PLATFORM = pathlib.Path(__file__).resolve().parents[2]


def switched(collect_lane, lanes):
    """The lanes load() defines: every one but a load lane with no Lakekeeper grant yet, which stays paused until its
    switch, as on AWS (definitions.lane_keys refuses it; the lineage lane failed the merge queue, #1888). A lane that
    only reads the catalog and writes serving objects (a by-PNU bake, W129) is its own asset."""
    granted = collect_lane.lakekeeper_declaration()["lanes"]
    return {job_id: lane for job_id, lane in lanes.items()
            if not collect_lane.started_by_inputs(lane) or granted.get(job_id, {}).get("write")
            or granted.get(job_id, {}).get("select")}


# A failing step here runs once: the lanes' retry waits minutes (collect.step_retry); a test of the retry asks for it.
ONE_ATTEMPT = {"max_retries": 0, "delay_seconds": 0, "backoff": "EXPONENTIAL", "jitter": "PLUS_MINUS"}
RETRY_AT_ONCE = {"max_retries": 1, "delay_seconds": 0, "backoff": "EXPONENTIAL", "jitter": "PLUS_MINUS"}


def attempts(result):
    """How many times the lane's step started in its run (a retry restarts it)."""
    return sum(event.event_type_value in ("STEP_START", "STEP_RESTARTED") for event in result.all_events)


def load(contract=None, step_retry=ONE_ATTEMPT):
    """foundation_dagster/lanes.py loaded afresh; `contract` the AWS
    contract (by default the real one with every lane's pause cleared), and `step_retry` its lanes' one step retry
    (collect.step_retry; by default one attempt, so a failing run here waits no minutes)."""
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
def client_most(platform):
    """{client: its most connections}: its pool times its most tasks, a number or the contract path of its autoscaling
    max_tasks (database.connection_budget)."""
    def tasks(value):
        if isinstance(value, int):
            return value
        node = platform
        for key in value.split("."):
            node = node[key]
        return node
    return {name: client["per_task"] * tasks(client["tasks"])
            for name, client in platform["database"]["connection_budget"]["clients"].items()}


class OneAssetAndOneSensorPerLane(unittest.TestCase):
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
        # W109e: the sale notice load is eager() on the three collectors here, and materializes the two tables it
        # writes (iceberg/<namespace>/<table>); its assets' group is silver.
        module, collect_lane = load()
        graph = module.defs.get_repository_def().asset_graph
        for table in ("industrial_land_sale_notice_fetch_attempt", "industrial_land_sale_notice_attachment"):
            node = graph.get(dagster.AssetKey(["iceberg", "silver", table]))
            self.assertEqual({key.to_user_string() for key in node.parent_keys},
                             {f"collect/industrial_land_sale_notice_{source}_collect" for source in ("factoryon", "ilis", "kicox")})
            # The lane's first table holds its ready check; every other one is also asked for when a run did not reach
            # it before its time limit (cut_off, W121g).
            self.assertIn(node.automation_condition.get_label(), {"inputs_or_code_changed", "inputs_changed_or_cut_off"})
        sensors = {sensor.name: sensor for sensor in module.defs.get_repository_def().sensor_defs}
        self.assertEqual(sensors["industrial_land_sale_notice_silver_automation"].run_tags[collect_lane.KIND_TAG], "silver")
        node = graph.get(dagster.AssetKey(["iceberg", "silver", "industrial_land_sale_notice_attachment"]))
        self.assertEqual(node.group_name, "silver")

    def test_a_load_after_a_load_starts_on_its_tables_and_a_ledger_load_is_its_own_asset(self):
        # W130 (coordinator 2026-12-04, option A): a load starts on the data version of every lane producing its
        # inputs, loads too (W135: from the write grants of the tables it selects). The canonical load reads the
        # profile Gold build's table and writes only the AWS ledger, so it is its own asset; it writes outbox events
        # with its rows, so the relay follows it as it follows a collector.
        module, collect_lane = load()
        graph = module.defs.get_repository_def().asset_graph
        canonical = dagster.AssetKey(["collect", "industrial_complex_canonical_load"])
        node = graph.get(canonical)
        # Its table's current table is an input of its own (collect_lane.input_tables): versioned apart from the table.
        self.assertEqual({key.to_user_string() for key in node.parent_keys},
                         {"iceberg/gold/industrial_complex_profile", "iceberg/gold/industrial_complex_profile__current"})
        self.assertEqual(node.automation_condition.get_label(), "inputs_or_code_changed")
        self.assertIn(canonical, graph.get(dagster.AssetKey(["outbox", "catalog"])).parent_keys)
        # A Gold build starts on its Silver loads' tables.
        gold = graph.get(dagster.AssetKey(["iceberg", "gold", "industrial_complex_profile"]))
        self.assertIn("iceberg/silver/industrial_complex", {key.to_user_string() for key in gold.parent_keys})

    def test_a_lane_cut_into_slices_asks_for_the_slices_whose_own_input_changed(self):
        # Coordinator 2026-12-10: the place link lane is one asset a source of the method list; each
        # depends on its own source table and the shared bridge and registry, not on another source's table, and a
        # run of some slices names them to the command and materializes the ones it placed.
        module, collect_lane = load()
        graph = module.defs.get_repository_def().asset_graph
        lane = collect_lane.contract()["collect"]["lanes"]["gold_place_link_versions_build"]
        cuts = collect_lane.slices(lane)
        self.assertEqual(cuts[0]["name"], "building_register_title")
        tables = {module.table_key(cut["input"]) for cut in cuts}
        shared = {module.table_key(table) for table in ("gold.place_id_bridge", "gold.place_id_registry")}
        for cut in cuts:
            with self.subTest(slice=cut["name"]):
                node = graph.get(dagster.AssetKey(["place", cut["name"]]))
                self.assertEqual(node.group_name, "gold")
                self.assertTrue(shared <= set(node.parent_keys))
                self.assertEqual(set(node.parent_keys) & tables, {module.table_key(cut["input"])})
        two = [dagster.AssetKey(["place", "a"]), dagster.AssetKey(["place", "b"])]
        sliced = {**lane, "env_prefix": "P"}
        self.assertEqual(module.selected_tables_environment(sliced, two, {two[1]}), {"P_SELECTED_SLICES": "b"})
        self.assertEqual(module.selected_tables_environment(sliced, two, set(two)), {})
        report = type("Report", (), {"summary": {"tables": ["gold.place_link"], "slices": ["a"]}})()
        self.assertEqual(module.finished_keys(two, set(two), report), two[:1])
        self.assertEqual(module.finished_keys(two, set(two), None), two)

    def test_a_load_starts_when_its_own_logic_changes_and_a_lane_carries_its_files_version(self):
        # Root ADR-0635 (coordinator 2026-12-03): a release that changes only the pairing rules re-pairs, as the host
        # did on the rules' digest. A load's condition holds Dagster's code_version_changed() until its sensor asks
        # (definitions.CODE_CHANGED), and every lane's assets carry its version: the Rust it runs
        # (code_versions) with the release files it is given (platform_files and their imports).
        module, collect_lane = load()

        def operands(condition):
            found = {type(condition).__name__}
            for child in condition.children:
                found |= operands(child)
            return found

        self.assertIn("CodeVersionChangedCondition", operands(module.start_condition({"started_by": "inputs"})))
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
                # A slice carries the shared files' version with its own entry (collect_lane.slices), a rebuilt table
                # its rebuild's (collect_lane.asset_code_version).
                cuts = {module.slice_key(lane, cut): cut for cut in collect_lane.slices(lane)}
                for key in module.lane_keys(job_id, lane, declaration):
                    expected = collect_lane.asset_code_version(lane, key, cuts.get(key))
                    self.assertRegex(expected, r"^[0-9a-f]{64}$")
                    self.assertEqual(graph.get(key).code_version, expected)

    def test_each_sensor_and_each_lane_job_carry_its_lane_s_run_tags_and_its_op_its_lane_s_pool(self):
        # A person starts a lane by its job, which carries what the sensor's runs carry; the
        # lane's op is in the lane's pool, so every run of the lane is.
        module, collect_lane = load()
        platform = collect_lane.contract()
        repository = module.defs.get_repository_def()
        # As a code server loads it: Dagster refuses a job named as an op (W120, the lane job named for its lane).
        repository.load_all_definitions()
        sensors = {sensor.name: sensor for sensor in repository.sensor_defs}
        for job_id, lane in switched(collect_lane, platform["collect"]["lanes"]).items():
            tags = collect_lane.run_tags(platform, job_id, lane)
            if lane.get("started_by") == collect_lane.HAND:
                # A lane a person alone starts has no sensor (collect_lane.HAND); its job carries its tags.
                self.assertNotIn(f"{job_id}_automation", sensors)
            else:
                self.assertEqual(sensors[f"{job_id}_automation"].run_tags, tags)
            job = repository.get_job(module.lane_job_name(job_id))
            self.assertEqual(job.run_tags, tags, job_id)
            if "tiles" in lane:
                continue  # its ops are its assets' (test_dagster_aws_tile_lane.py holds their pools)
            self.assertEqual({node.definition.pool for node in job.graph.node_dict.values()
                              if node.definition.name == job_id}, {collect_lane.pool(job_id, lane)}, job_id)

    def test_each_sensor_is_evaluated_at_the_contract_s_interval_not_dagster_s_thirty_seconds(self):
        # At 30 s the 15 lanes' sensors ticked 25 times a minute, 52 SQL statements each, the
        # daemon at 79 % of its 0.25 vCPU and the database's CPU past its baseline (2026-12-02).
        module, collect_lane = load()
        interval = collect_lane.contract()["dagster"]["automation"]["minimum_interval_seconds"]
        sensors = [sensor for sensor in module.defs.get_repository_def().sensor_defs
                   if sensor.name.endswith("_automation")]
        self.assertTrue(sensors)
        self.assertEqual({sensor.minimum_interval_seconds for sensor in sensors}, {interval})
        self.assertGreater(interval, 30)

    def test_a_paused_lane_has_no_asset_no_sensor_and_no_read_check(self):
        _, collect_lane = load()
        real = collect_lane.contract

        def paused():
            platform = real()
            platform["collect"]["lanes"]["onbid_public_auction_collect"]["paused"] = True
            return platform

        module, _ = load(contract=paused)
        keys = {key.to_user_string() for key in module.defs.get_repository_def().asset_graph.get_all_asset_keys()}
        sensors = {sensor.name for sensor in module.defs.get_repository_def().sensor_defs}
        self.assertNotIn("collect/onbid_public_auction_collect", keys)
        self.assertNotIn("source_read/onbid_public_auction_collect", keys)
        self.assertNotIn("onbid_public_auction_collect_automation", sensors)
        self.assertIn("collect/pension_workplace_collect", keys)

    def test_a_source_that_drops_what_ended_is_held_to_its_landed_bound(self):
        module, collect_lane = load()
        node = module.defs.get_repository_def().asset_graph.get(dagster.AssetKey(["source_read", "onbid_public_auction_collect"]))
        bound = collect_lane.job("onbid_public_auction_collect")["expected_outcome"]["landed_within_hours"]
        self.assertEqual(node.freshness_policy.fail_window.to_timedelta(), datetime.timedelta(hours=bound))


class Committed:
    """A Pipes session whose command committed snapshot `snapshot` of each of `tables` (the publisher's
    commit_line::report): the tables' data versions."""

    def __init__(self, tables, snapshot):
        self.tables, self.snapshot = tables, snapshot

    def get_results(self, implicit_materializations=False):
        return [dagster.MaterializeResult(asset_key=dagster.AssetKey(["iceberg", *table.split(".", 1)]),
                                          metadata={"snapshot_id": dagster.MetadataValue.text(self.snapshot)})
                for table in self.tables]


def ran(word, state_read=None, state_written=None, committed=(), snapshot="7"):
    """What collect_lane.collect returns for a run whose command reported `word` and committed `committed` (tables)
    at `snapshot`, and no other Pipes message the step yields."""
    from foundation_dagster import collect_lane

    return {"outcome": word, "state_read": state_read, "state_written": state_written, "seconds": 1.0,
            "report": collect_lane.Report(outcome=word, record=Committed(committed, snapshot) if committed else None)}


@unittest.skipIf(dagster is None, "Dagster is not installed here")
class WhatARunReports(unittest.TestCase):
    JOB = "onbid_public_auction_collect"

    def run_lane(self, collect, instance=None, step_retry=ONE_ATTEMPT):
        module, collect_lane = load(step_retry=step_retry)
        asset = next(definition for definition in module.defs.assets if getattr(definition, "node_def", None)
                     and definition.node_def.name == self.JOB)
        with mock.patch.object(collect_lane, "collect", collect), mock.patch.dict(sys.modules, {"boto3": mock.MagicMock()}):
            return dagster.materialize([asset], instance=instance, raise_on_error=False), collect_lane

    def versions(self, result):
        return {event.asset_key.to_user_string(): (event.materialization.tags or {}).get("dagster/data_version")
                for event in result.get_asset_materialization_events()}

    def checks(self, result):
        return {event.asset_check_evaluation_data.check_name: event.asset_check_evaluation_data.passed
                for event in result.all_events if event.event_type_value == "ASSET_CHECK_EVALUATION"}

    def materialized(self, result):
        return {event.asset_key.to_user_string() for event in result.get_asset_materialization_events()}

    def test_a_family_run_cut_off_materializes_only_the_tables_it_finished(self):
        # W121g, 2026-12-08: the run names the tables it finished (its outcome summary's `tables`); the others are not
        # materialized and fail their within-time-limit check, so the lane's condition asks for them again (cut_off).
        module, collect_lane = load()
        job = "silver_refresh_hub_lane_family"
        keys = module.lane_keys(job, {"started_by": "inputs"}, collect_lane.lakekeeper_declaration())
        finished = [".".join(key.path[1:]) for key in keys[:3]]
        asset = next(definition for definition in module.defs.assets if getattr(definition, "node_def", None)
                     and definition.node_def.name == job)
        report = collect_lane.Report(outcome="changed", summary={"line": "x", "tables": finished})
        seen = {}

        def collect(*args, **kwargs):
            seen["env"] = kwargs
            return {"outcome": "changed", "state_read": None, "state_written": None, "seconds": 1.0, "report": report}

        with mock.patch.object(collect_lane, "collect", collect), mock.patch.dict(sys.modules, {"boto3": mock.MagicMock()}):
            result = dagster.materialize([asset], raise_on_error=False)
        self.assertTrue(result.success)
        self.assertEqual(self.materialized(result), {key.to_user_string() for key in keys[:3]})
        reached = {event.asset_check_evaluation_data.asset_key: event.asset_check_evaluation_data.passed
                   for event in result.all_events
                   if event.event_type_value == "ASSET_CHECK_EVALUATION"
                   and event.asset_check_evaluation_data.check_name == module.WITHIN_TIME_LIMIT}
        self.assertEqual(reached, {key: key in keys[:3] for key in keys})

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
        tables = collect_lane.lakekeeper_declaration()["lanes"][self.JOB]["write"]
        wrote, _ = self.run_lane(lambda *a, **k: ran("changed", committed=tables), instance)
        result, _ = self.run_lane(waits, instance)
        self.assertTrue(result.success)
        self.assertFalse(self.checks(result)["ready"])
        self.assertEqual(set(self.versions(result).values()), {"7"}, "nothing downstream starts")
        self.assertEqual({module.alerts.settled(instance, each).run_id for each in keys}, {wrote.run_id})
        written = {each: instance.fetch_materializations(each, limit=2).records[-1] for each in keys}
        self.assertEqual({each: module.settled_code_version(instance, each) for each in keys},
                         {each: record.asset_materialization.tags.get("dagster/code_version")
                          for each, record in written.items()})

    def test_only_an_approved_national_run_may_build_a_current_table_never_built(self):
        module, _ = load()  # root ADR-0656 §8: a first build reads the parent's whole history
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
                         {"ready": False, "loaded": False, "within_time_limit": True, "not_stopped": True})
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

    def test_a_load_stopped_on_a_spent_budget_is_asked_again_once_when_the_release_changes(self):
        # Coordinator 2026-12-10 (W134): industrial_complex_edge_export spent its budget at 12:20Z and the fix #2252
        # deployed after it; the lane runs only the publisher's Rust, so no code version moved and nothing asked it again
        # until an input would. A release asks once for a table a run of an earlier release stopped on a spent budget;
        # the same release asks nothing, nor does a rule's stop.
        module, collect_lane = load(step_retry=RETRY_AT_ONCE)
        self.JOB = "industrial_land_sale_notice_silver"
        ask = module.defs.get_sensor_def(module.RELEASE_SENSOR)
        keys = module.lane_keys(self.JOB, {"started_by": "inputs"}, collect_lane.lakekeeper_declaration())

        def asked(instance, image, ran_in):
            storage = instance.event_log_storage
            with mock.patch.object(module, "run_image", return_value=ran_in), \
                    mock.patch.dict(os.environ, {module.CURRENT_IMAGE_ENV: image}), \
                    mock.patch.object(storage, "get_latest_asset_check_execution_by_key",
                                      wraps=storage.get_latest_asset_check_execution_by_key) as check_reads, \
                    mock.patch.object(instance, "get_runs", wraps=instance.get_runs) as run_reads:
                result = ask.evaluate_tick(dagster.build_sensor_context(instance=instance, definitions=module.defs))
            # One read of every load's checks and at most one of their runs a tick, whatever the number of lanes: the
            # code server's ticks share a 60 s limit (W136 2026-12-11: about 160 single reads timed out every tick).
            self.assertEqual((check_reads.call_count, run_reads.call_count <= 1), (1, True))
            return [(request.run_key, request.job_name, sorted(request.asset_selection)) for request in result.run_requests]

        stopped = {}
        for name, report, runs in (("spent", None, 2), ("rule", collect_lane.Report(outcome=collect_lane.STOPPED), 1)):
            def failed(*args, report=report, **kwargs):
                raise collect_lane.RunFailed("publish-industrial-land-sale-notice exited 1 (failed)", report)

            instance = dagster.DagsterInstance.ephemeral()
            for _ in range(runs):
                result, _ = self.run_lane(failed, instance=instance, step_retry=RETRY_AT_ONCE)
            self.assertFalse(self.checks(result)["not_stopped"])
            stopped[name] = instance
        self.assertEqual(asked(stopped["spent"], "release-2", "release-1"),
                         [(f"{self.JOB}@release-2", module.lane_job_name(self.JOB), sorted(keys))])
        self.assertEqual(asked(stopped["spent"], "release-1", "release-1"), [], "the release it stopped in")
        self.assertEqual(asked(stopped["rule"], "release-2", "release-1"), [], "a rule's stop")

    def test_a_check_written_before_the_spent_marker_counts_its_failed_runs(self):
        # Coordinator 2026-12-11 (W134): industrial_complex_edge_export last failed (12-10 12:20Z) in a release that
        # wrote FAILED_RUNS but no SPENT (#2228 to #2292), so the release sensor never asked it again. Such a check is
        # spent when its count passed the budget, as that release decided; SPENT, where written, decides.
        module, _ = load()
        value = dagster.MetadataValue
        self.assertEqual(
            [module.spent_budget({module.FAILED_RUNS: value.int(2)}, 1),
             module.spent_budget({module.FAILED_RUNS: value.int(1)}, 1),
             module.spent_budget({module.FAILED_RUNS: value.int(5), module.SPENT: value.bool(False)}, 1),
             module.spent_budget({module.SPENT: value.bool(True)}, 1),
             module.spent_budget({}, 1)],
            [True, False, False, True, False])

    def test_a_failed_run_records_collected_failed_and_fails(self):
        _, collect_lane = load()

        def failed(*args, **kwargs):
            raise collect_lane.RunFailed("collect-data-go-kr-onbid exited 1 (failed)")

        result, _ = self.run_lane(failed)
        self.assertFalse(result.success)
        self.assertEqual(self.checks(result), {"ready": True, "collected": False})


@unittest.skipIf(dagster is None, "Dagster is not installed here")
class TheConditionStartsIt(unittest.TestCase):
    """W109f: Dagster 1.13.27's since_last_handled() counts an asset's first evaluation as handled, so eager() never
    started a new asset and the first load and collectors of W109e waited for a hand start. Every lane's one condition
    (definitions.start_condition) starts a new or missing asset on its first evaluation, once."""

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

    def requests(self, module, key, times, between=None):
        """What each evaluation at `times` requests of `key`, one instance and cursor; `between(i, instance)` runs
        before evaluation i."""
        instance, cursor, asked = dagster.DagsterInstance.ephemeral(), None, []
        for index, at in enumerate(times):
            if between:
                between(index, instance)
            result = dagster.evaluate_automation_conditions(defs=module.defs, instance=instance, cursor=cursor,
                                                            asset_selection=dagster.AssetSelection.assets(key),
                                                            evaluation_time=at)
            cursor = result.cursor
            asked.append(result.total_requested)
        return asked

    def test_a_new_collector_starts_at_once_then_at_each_beat_and_never_twice_for_one(self):
        module, collect_lane = load()
        key = dagster.AssetKey(["collect", "pension_workplace_collect"])
        cron, _ = collect_lane.beat(collect_lane.contract()["collect"]["lanes"]["pension_workplace_collect"])
        minute, hour = (int(part) for part in cron.split()[:2])
        day = datetime.datetime(2026, 11, 27, tzinfo=datetime.timezone.utc)
        before = day + datetime.timedelta(hours=hour, minutes=minute) - datetime.timedelta(minutes=5)
        after = [before + datetime.timedelta(minutes=minutes) for minutes in (1, 10, 15)]
        # New: asked on its first evaluation with no hand start, not again; then once after the beat's tick.
        self.assertEqual(self.requests(module, key, [before, *after]), [1, 0, 1, 0])

    def test_a_new_load_starts_at_once_then_on_its_inputs(self):
        module, _ = load()
        key = dagster.AssetKey(["iceberg", "silver", "industrial_land_sale_notice_fetch_attempt"])
        collector = dagster.AssetKey(["collect", "industrial_land_sale_notice_kicox_collect"])
        start = datetime.datetime(2026, 11, 27, tzinfo=datetime.timezone.utc)
        times = [start + datetime.timedelta(minutes=minutes) for minutes in range(7)]
        versions = {2: "a", 4: "a", 5: "b"}

        def collected(index, instance):
            if index in versions:
                instance.report_runless_asset_event(dagster.AssetMaterialization(
                    asset_key=collector, tags={"dagster/data_version": versions[index]}))

        # The rebuild from Bronze starts by itself (W109e launched it by hand); then each change of a collector's data
        # version starts it once, and a quiet run of it (materialized at the same version) starts nothing.
        self.assertEqual(self.requests(module, key, times, collected), [1, 0, 1, 0, 0, 1, 0])

    def test_a_load_that_waits_starts_again_at_each_waiting_tick_until_it_is_ready(self):
        # A load whose catalog slot (or a table it reads) is not there yet waits: while its last ready check failed,
        # each tick of the contract's waiting_load_cron starts it once; once a run finds it ready, none does.
        module, collect_lane = load()
        # The lane's first table holds its ready check; its tables run together.
        key = module.lane_keys("industrial_land_sale_notice_silver", {"started_by": "inputs"},
                               collect_lane.lakekeeper_declaration())[0]
        cron = collect_lane.contract()["collect"]["waiting_load_cron"]
        self.assertEqual(cron.split()[0], "*/15", "the times below step across its quarter hours")
        start = datetime.datetime(2026, 11, 27, 0, 1, tzinfo=datetime.timezone.utc)
        times = [start + datetime.timedelta(minutes=minutes) for minutes in (0, 5, 10, 16, 20, 31, 46, 61)]

        def ready(passed):
            return dagster.AssetCheckEvaluation(asset_key=key, check_name=module.READY, passed=passed)

        def slot(index, instance):
            # Its first run (asked at 00:01, a new asset) is not ready; the run the 00:15 tick asked finds its slot.
            if index in (1, 4):
                instance.report_runless_asset_event(ready(index == 4))

        # 00:01 new; 00:06 and 00:11 wait for the tick; 00:17 the 00:15 tick; ready from 00:21: none again.
        self.assertEqual(self.requests(module, key, times, slot), [1, 0, 0, 1, 0, 0, 0, 0])

    def test_a_load_whose_run_failed_is_asked_again_at_each_waiting_tick_and_one_a_rule_stopped_is_not(self):
        # Coordinator 2026-12-10 (W134): the catalog's 503s failed the HUB family and RT on every run from 2026-12-09
        # 15Z, longer than the step's retry; after the fix their conditions never asked again, and W121g re-executed
        # them by hand. While a table's latest run failed, each tick of the waiting cron asks for it once; a run a rule
        # ended (its NOT_STOPPED check failed) is not asked for again.
        module, collect_lane = load(step_retry=RETRY_AT_ONCE)
        job = "industrial_land_sale_notice_silver"
        key = module.lane_keys(job, {"started_by": "inputs"}, collect_lane.lakekeeper_declaration())[0]
        asset = next(definition for definition in module.defs.assets if getattr(definition, "node_def", None)
                     and definition.node_def.name == job)
        self.assertEqual(collect_lane.contract()["collect"]["waiting_load_cron"].split()[0], "*/15")
        start = datetime.datetime(2026, 11, 27, 0, 1, tzinfo=datetime.timezone.utc)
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
                        mock.patch.dict(sys.modules, {"boto3": mock.MagicMock()}):
                    self.assertFalse(dagster.materialize([asset], instance=instance, raise_on_error=False).success)

        # 00:01 new; 00:06 waits for the tick; 00:16 and 00:31 the ticks ask again; 00:46 and 01:01: stopped, none.
        self.assertEqual(self.requests(module, key, times, run), [1, 0, 1, 0, 1, 0, 0])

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
        start = datetime.datetime(2026, 11, 27, 0, 1, tzinfo=datetime.timezone.utc)
        times = [start + datetime.timedelta(minutes=minutes) for minutes in (0, 5, 15, 20, 30, 45, 50, 55, 60, 65, 75)]

        def failed(*args, **kwargs):
            raise collect_lane.RunFailed("publish-industrial-land-sale-notice exited 1 (failed)")

        def run(index, instance):
            # The runs asked at 00:01 and 00:16 fail (the second spends the budget of one); an input moves before
            # 00:51, and the run it asked fails before 00:56 as the first of a new count.
            if index == 6:
                instance.report_runless_asset_event(dagster.AssetMaterialization(
                    asset_key=upstream, tags={"dagster/data_version": "moved"}))
            if index in (1, 3, 7):
                with mock.patch.object(collect_lane, "collect", failed), \
                        mock.patch.dict(sys.modules, {"boto3": mock.MagicMock()}):
                    self.assertFalse(dagster.materialize([asset], instance=instance, raise_on_error=False).success)

        # 00:01 new; 00:16 the tick; 00:31 and 00:46: spent, none; 00:51 the input moved; 01:01 and 01:16 the ticks.
        self.assertEqual(self.requests(module, key, times, run), [1, 0, 1, 0, 0, 0, 1, 0, 1, 0, 1])

    def test_a_family_run_stopped_at_its_time_limit_is_asked_again_for_only_the_tables_it_did_not_reach(self):
        # W121g, 2026-12-08: the HUB family's run ends at its time limit ("the next run starts there"), and no next run
        # came until its inputs changed. Each table is its own asset; the run materializes what it finished and records
        # the others' within-time-limit check failed, and the next tick asks for exactly those, once. A run that waited
        # or failed records the check passed: it asks for nothing.
        module, collect_lane = load()
        keys = module.lane_keys("silver_refresh_hub_lane_family", {"started_by": "inputs"},
                                collect_lane.lakekeeper_declaration())
        self.assertGreater(len(keys), 3)
        instance, cursor, asked = dagster.DagsterInstance.ephemeral(), None, []
        reached, rest = keys[:2], keys[2:]
        for index in range(4):
            if index == 1:
                for each in keys:
                    if each in reached:
                        instance.report_runless_asset_event(dagster.AssetMaterialization(asset_key=each))
                    instance.report_runless_asset_event(dagster.AssetCheckEvaluation(
                        asset_key=each, check_name=module.WITHIN_TIME_LIMIT, passed=each in reached))
            if index == 3:
                for each in keys:
                    instance.report_runless_asset_event(dagster.AssetCheckEvaluation(
                        asset_key=each, check_name=module.WITHIN_TIME_LIMIT, passed=True))
            # At the clock's own time: the check evaluations reported between ticks are stamped now.
            result = dagster.evaluate_automation_conditions(
                defs=module.defs, instance=instance, cursor=cursor, asset_selection=dagster.AssetSelection.assets(*keys))
            cursor = result.cursor
            asked.append({each for each in keys if result.get_num_requested(each)})
        # New tables start at once; then only what the run did not reach; then nothing; a waiting or failed run: nothing.
        self.assertEqual(asked, [set(keys), set(rest), set(), set()])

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
                           automation_condition=module.start_condition({"started_by": "inputs"}))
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

    def test_every_lane_has_the_one_condition(self):
        module, collect_lane = load()
        graph = module.defs.get_repository_def().asset_graph
        lanes = switched(collect_lane, collect_lane.contract()["collect"]["lanes"])
        declaration = collect_lane.lakekeeper_declaration()
        for job_id, lane in lanes.items():
            if "tiles" in lane:
                continue  # the four assets' own conditions (test_dagster_aws_tile_lane.py)
            for key in module.lane_keys(job_id, lane, declaration):
                condition = graph.get(key).automation_condition
                if lane.get("started_by") == collect_lane.HAND:
                    self.assertIsNone(condition, job_id)  # a person alone starts it: no condition asks
                    continue
                self.assertIn("handled", repr(condition), job_id)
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

    def run_load(self, word, verdict, instance=None):
        """`verdict(table)`: (passed, severity, findings) of each rule of the table, as contract_checks reports every
        rule of each table it judges."""
        module, collect_lane = load()
        from foundation_dagster import contract_rules

        rules = contract_rules.contract_rules(collect_lane.CONTRACTS)
        region = collect_lane.region_rule_here(collect_lane.lakekeeper_declaration())
        self.reported = []

        def judged(tables):
            self.reported = [(table, check, *verdict(table)) for table in tables for check in rules[table]
                             if region or check != contract_rules.REGION_CODES_PAIRED]
            return self.reported

        definitions = [definition for definition in module.defs.assets
                       if getattr(definition, "node_def", None) and definition.node_def.name == self.LOAD]
        checks = [definition for definition in module.defs.asset_checks if definition.node_def.name == f"{self.LOAD}_contract"]
        tables = collect_lane.lakekeeper_declaration()["lanes"][self.LOAD]["write"]
        result = ran(word, committed=tables if word == "changed" else ())
        with mock.patch.object(collect_lane, "collect", lambda *a, **k: result),                 mock.patch.object(collect_lane, "contract_checks", lambda job_id, tables, *rest, **named: judged(tables)),                 mock.patch.dict(sys.modules, {"boto3": mock.MagicMock()}):
            job = dagster.Definitions(assets=definitions, asset_checks=checks).resolve_implicit_global_asset_job_def()
            return job.execute_in_process(instance=instance or dagster.DagsterInstance.ephemeral(), raise_on_error=False)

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

    def test_a_table_s_row_account_is_this_run_s_commits_of_it(self):
        # W121g, coordinator 2026-12-16: the rows check holds a table to what this run's commits said became of the
        # rows they read (the shared commit's row_account on its materialization); a table the run did not commit,
        # or committed in another run, has nothing to explain: {}.
        module, _ = load()
        account = {"unit": "rows", "property": "pnu", "whole": False, "from_empty": False,
                   "groups": {"99": {"read": 3, "dropped": {"unresolved_pnu": 1}, "replaced": 0}}}
        events = {module.table_key(table): mock.Mock(run_id=run, asset_materialization=dagster.AssetMaterialization(
            asset_key=module.table_key(table), metadata={module.ROW_ACCOUNT: account, module.SNAPSHOT_ID: "5"}))
            for table, run in (("silver.mine", "run-1"), ("silver.earlier", "run-0"))}
        instance = mock.Mock(get_latest_materialization_event=events.get)
        self.assertEqual(module.row_accounts(instance, ["silver.mine", "silver.earlier", "silver.never"], "run-1"),
                         {"silver.mine": account, "silver.earlier": {}, "silver.never": {}})

    def test_a_load_that_wrote_nothing_skips_them(self):
        def never(table):
            raise AssertionError("no table changed, so nothing is judged")

        instance = dagster.DagsterInstance.ephemeral()
        judged = self.run_load("changed", lambda table: (True, "ERROR", {}), instance)
        result = self.run_load("unchanged", never, instance)
        self.assertTrue(result.success)
        self.assertTrue(self.evaluations(judged))
        self.assertEqual(self.evaluations(result), {})


# A fake files command under Dagster Pipes: the step names no check (no extras), and it reports one materialization
# whose summary has each file of FILE_IDS, as building_hub_bulk_collect::run_files does through pipes::outcome.
FILES_PUBLISHER = r"""
import base64, json, os, sys, zlib


def param(name):
    return json.loads(zlib.decompress(base64.b64decode(os.environ[name])))


context = param("DAGSTER_PIPES_CONTEXT")
context = json.loads(open(context["path"], encoding="utf-8").read()) if "path" in context else context["data"]
assert not context["extras"], context["extras"]
files = os.environ[os.environ["FAKE_PREFIX"] + "_FILE_IDS"].split(",")
summary = {"files": {file: {"status": "succeeded", "checksum_sha256": "sha-" + file} for file in files},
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
class FilesAreTheLanesPartitions(unittest.TestCase):
    """Root ADR-0623, 2026-12-03 W101e note (the JobBus's lease and attempts, replaced): a lane with `files` adds its
    plan's provider files as dynamic partitions at its beat, on_missing() starts one run of the new ones, the run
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
        self.assertEqual(files.specs_by_key[key].automation_condition.get_label(), "on_missing")
        self.assertEqual({dep.asset_key for dep in files.specs_by_key[key].deps}, {dagster.AssetKey(["collect", self.JOB])})
        # The lane's pool: the plan run and a files run of the lane never run at once.
        self.assertEqual(files.node_def.pool, collect_lane.pool(self.JOB, lane))
        repository = module.defs.get_repository_def()
        sensor = next(sensor for sensor in repository.sensor_defs if sensor.name == f"{self.JOB}_files_automation")
        self.assertEqual(sensor.run_tags, collect_lane.files_run_tags(platform, self.JOB, lane))
        self.assertFalse([tag for tag in sensor.run_tags if "retr" in tag], "its step has the lanes' one retry")
        # No backfill: one run per new file (dagster 1.13.27 automation_tick_evaluation_context.build_run_requests:
        # without backfills a run request is made per partition, the backfill policy unread), with the lane's tags.
        self.assertFalse(sensor.emit_backfills)
        self.assertEqual(sensor.run_tags[collect_lane.PRIORITY_TAG], "-1", "a plan of the pool goes before a file")
        self.assertIn(f"{self.JOB}_files_job", {job.name for job in repository.get_all_jobs()})

    def test_a_lane_whose_plan_gives_its_task_many_files_runs_them_in_runs_of_that_many(self):
        # W123o: one file a run spent ~86% of 195 s on starts and stops (run 7cae805b); the RAON lane's sensor emits
        # backfills, whose runs follow the asset's multi_run policy and carry the sensor's tags (dagster 1.13.27).
        module, collect_lane = load()
        platform = collect_lane.contract()
        job = "vworld_dataset_sweep"
        lane = platform["collect"]["lanes"][job]
        catalog = json.loads((PLATFORM / "docs" / "catalog" / "public-source-endpoint-catalog.v1.json").read_text(
            encoding="utf-8"))
        per_run = catalog["daily_collections"]["source_sweep"]["selection_archive_max_files_per_run"]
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

        with mock.patch.object(collect_lane, "collect", collect), mock.patch.dict(sys.modules, {"boto3": mock.MagicMock()}):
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
        with mock.patch.object(collect_lane, "collect", collect), mock.patch.dict(sys.modules, {"boto3": mock.MagicMock()}):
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

    def test_new_files_start_once_and_a_failed_one_is_not_started_again(self):
        module, _ = load()
        key = dagster.AssetKey(["collect", self.JOB, "files"])
        instance, cursor, asked = dagster.DagsterInstance.ephemeral(), None, []
        instance.report_runless_asset_event(dagster.AssetMaterialization(dagster.AssetKey(["collect", self.JOB])))
        for added in (["F1", "F2"], [], ["F3"], []):
            if added:
                instance.add_dynamic_partitions(f"{self.JOB}_files", added)
            result = dagster.evaluate_automation_conditions(defs=module.defs, instance=instance, cursor=cursor,
                                                            asset_selection=dagster.AssetSelection.assets(key))
            cursor = result.cursor
            asked.append(sorted(result.get_requested_partitions(key)))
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
                    mock.patch.dict(sys.modules, {"boto3": mock.MagicMock()}), \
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
class TheSweepIsHeldToWhatBronzeLacks(unittest.TestCase):
    """Root ADR-0514 §3 on AWS (the host's "listed but not in Bronze" page left with its sweep, #1949): the V-World
    sweep's plan has the blocking check `unfetched`, which fails when a source lacks in Bronze a listed file older than
    the contract's bound, so the plan's run fails and the run failure alarm reports it; the plan's files are added
    first, and the check does not hold back the files' start (on_missing() waits for no check). Incident it prevents:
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

        with mock.patch.object(collect_lane, "collect", collect), mock.patch.dict(sys.modules, {"boto3": mock.MagicMock()}):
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

            with mock.patch.object(module.task_lane, "collect", cut),                     mock.patch.dict(sys.modules, {"boto3": mock.MagicMock()}):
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
        with mock.patch.object(collect_lane, "collect", not_ready), mock.patch.dict(sys.modules, {"boto3": mock.MagicMock()}):
            result = dagster.materialize([asset], instance=dagster.DagsterInstance.ephemeral(), raise_on_error=False)
        checks = {event.asset_check_evaluation_data.check_name: event.asset_check_evaluation_data
                  for event in result.all_events if event.event_type_value == "ASSET_CHECK_EVALUATION"}
        self.assertTrue(result.success)
        self.assertEqual(checks["unfetched"].severity, dagster.AssetCheckSeverity.WARN)


INSTANCE_ENVIRONMENT = {name: "synthetic" for name in (
    "DAGSTER_PG_HOST", "DAGSTER_PG_DB", "DAGSTER_PG_USERNAME", "DAGSTER_PG_PASSWORD", "DAGSTER_RUN_TASK_ROLE_ARN",
    "DAGSTER_RUN_EXECUTION_ROLE_ARN", "DAGSTER_LOG_GROUP", "DAGSTER_PG_PASSWORD_SECRET",
    "DAGSTER_RUN_TASK_DEFINITION_PREFIX")} | {"DAGSTER_PG_PORT": "5432"}


def aws_concurrency():
    """The `concurrency` section of deploy/dagster.yaml, as Dagster loads it (2026-11-23: a section the host's Dagster
    refused restarted its daemon in a loop; a test that reads the file as text would not have seen it)."""
    from dagster._core.instance.config import dagster_instance_config

    with mock.patch.dict(os.environ, INSTANCE_ENVIRONMENT):
        config, _ = dagster_instance_config(str(AWS.parent / "deploy"), config_filename="dagster.yaml")
    return config["concurrency"]


def dequeued(in_progress, queued, seen=True):
    """The labels of the queued runs Dagster's own dequeue (QueuedRunCoordinatorDaemon._get_runs_to_dequeue) starts,
    under deploy/dagster.yaml's concurrency, with the runs `in_progress` started. A run is (label, lane, how): how is
    "sensor" (the implicit asset job on the lane's assets, as the automation sensor, a backfill or the asset graph
    starts it), "files" (that job on the lane's files, as their automation starts it) or "job" (the lane's job, the
    attended start). `seen`: Dagster has seen a run of every lane before, so
    every lane's pool is there (what production is after each lane's first run)."""
    import warnings

    from dagster._core.remote_origin import RegisteredCodeLocationOrigin, RemoteJobOrigin, RemoteRepositoryOrigin
    from dagster._core.test_utils import instance_for_test
    from dagster._daemon.run_coordinator.queued_run_coordinator_daemon import QueuedRunCoordinatorDaemon

    module, collect_lane = load()
    platform = collect_lane.contract()
    declaration = collect_lane.lakekeeper_declaration()
    repository = module.defs.get_repository_def()
    origin = RemoteRepositoryOrigin(RegisteredCodeLocationOrigin("foundation-aws"), "__repository__")
    overrides = {"run_coordinator": {"module": "dagster._core.run_coordinator", "class": "QueuedRunCoordinator"},
                 "concurrency": aws_concurrency()}
    with warnings.catch_warnings():
        warnings.simplefilter("ignore")
        with instance_for_test(overrides=overrides) as instance:
            def create(run, status):
                label, job_id, how = run
                lane = platform["collect"]["lanes"][job_id]
                if how == "job":
                    job, selection = repository.get_job(module.lane_job_name(job_id)), None
                elif how == "files":
                    job, selection = repository.get_implicit_global_asset_job_def(), {module.files_key(job_id)}
                else:
                    job = repository.get_implicit_global_asset_job_def()
                    selection = set(module.lane_keys(job_id, lane, declaration))
                # The lane's run tags, which its sensor and its job both carry; a run of
                # its files, the files' automation's.
                lane_tags = collect_lane.files_run_tags if how == "files" else collect_lane.run_tags
                tags = {**lane_tags(platform, job_id, lane), "test/label": label}
                instance.create_run_for_job(job, asset_selection=selection, status=status, tags=tags,
                                            remote_job_origin=RemoteJobOrigin(origin, job.name))

            if seen:
                # Every lane's pool as Dagster makes it the first time it sees a run of the lane (its default limit).
                for job_id, lane in platform["collect"]["lanes"].items():
                    instance.event_log_storage.initialize_concurrency_limit_to_default(collect_lane.pool(job_id, lane))
            for run in in_progress:
                create(run, dagster.DagsterRunStatus.STARTED)
            for run in queued:
                create(run, dagster.DagsterRunStatus.QUEUED)
            daemon = QueuedRunCoordinatorDaemon(interval_seconds=1)
            batch = daemon._get_runs_to_dequeue(instance, instance.get_concurrency_config(), fixed_iteration_time=None)
            return sorted(run.tags["test/label"] for run in batch)


@unittest.skipIf(dagster is None, "Dagster is not installed here")
class OneRunOfALaneAtATime(unittest.TestCase):
    """2026-12-01/02: a hand-started Onbid catch-up redid the scheduled run, and a hand-started
    RTMS task ran beside the lane's first run, because the in-progress guard was the sensor's condition only."""

    RTMS, ONBID, COURT = "data_go_kr_rtms_collect", "onbid_public_auction_collect", "court_auction_collect"

    def test_the_instance_gives_each_pool_one_slot_for_a_whole_run_and_the_queue_no_tag_limit(self):
        concurrency = aws_concurrency()
        self.assertEqual(concurrency["pools"], {"granularity": "run", "default_limit": 1})
        self.assertEqual(set(concurrency["runs"]), {"max_concurrent_runs"})

    def test_a_lane_s_second_run_waits_whatever_started_it_and_another_lane_s_run_starts(self):
        started = [("rtms backfill", self.RTMS, "sensor")]
        queued = [("rtms by its job", self.RTMS, "job"), ("rtms from the asset graph", self.RTMS, "sensor"),
                  ("court auction", self.COURT, "sensor")]
        self.assertEqual(dequeued(started, queued), ["court auction"])
        # And the other way round: the lane's job holds the lane against the sensor's run.
        self.assertEqual(dequeued([("rtms by its job", self.RTMS, "job")], [("rtms beat", self.RTMS, "sensor")]), [])

    def test_a_login_holds_every_lane_that_signs_in_with_it_and_a_service_key_holds_none(self):
        # data.go.kr limits each API on its own (addendum g) and Onbid
        # and RTMS ask none in common, so they run at once; the V-World login is one session of an account, so its
        # lanes take turns. Which key is a login is read from its slot's fields (collect.source_secret_fields).
        _, collect_lane = load()
        platform = collect_lane.contract()
        lanes = platform["collect"]["lanes"]
        self.assertEqual(collect_lane.pool(self.RTMS, lanes[self.RTMS], platform), self.RTMS)
        self.assertEqual(collect_lane.pool(self.ONBID, lanes[self.ONBID], platform), self.ONBID)
        self.assertEqual(dequeued([("rtms beat", self.RTMS, "sensor")], [("onbid beat", self.ONBID, "sensor")]),
                         ["onbid beat"])
        logins = {key for key in platform["collect"]["source_secrets"] if collect_lane.is_login(platform, key)}
        self.assertEqual(logins, {"VWORLD_LOGIN"})
        signed_in = sorted(job_id for job_id, lane in lanes.items() if "VWORLD_LOGIN" in lane.get("secrets", []))
        self.assertGreater(len(signed_in), 1)
        self.assertEqual({collect_lane.pool(job_id, lanes[job_id], platform) for job_id in signed_in},
                         {"key/VWORLD_LOGIN"})
        self.assertEqual(collect_lane.pool(self.COURT, lanes[self.COURT], platform), self.COURT)
        with self.assertRaises(ValueError):
            collect_lane.pool("two keys", {"secrets": ["A", "B"]}, platform)
        self.assertNotIn(collect_lane.PRIORITY_TAG, collect_lane.run_tags(platform, self.ONBID, lanes[self.ONBID]))

    def test_a_plan_of_the_pool_goes_before_the_next_file_of_a_backlog(self):
        # W123n: 196 runs of the V-World sweep's RAON archives, one per file, waited in its pool, and the lane's daily
        # plan queued behind them would have waited for all of them (about 18 hours). The files' runs are one below
        # the lane's own, so the plan waits for the file in progress at most.
        sweep = "vworld_dataset_sweep"
        backlog = [(f"file {n}", sweep, "files") for n in range(3)]
        self.assertEqual(dequeued([], [*backlog, ("daily plan", sweep, "sensor")]), ["daily plan"])
        self.assertEqual(dequeued([], backlog), ["file 0"], "with no plan waiting the files go one at a time")

    def test_two_queued_runs_of_one_lane_start_one(self):
        self.assertEqual(len(dequeued([], [("first", self.ONBID, "job"), ("second", self.ONBID, "sensor")])), 1)

    def test_a_pool_dagster_has_never_seen_holds_only_from_the_queue_s_next_pass(self):
        # Dagster's own behaviour, pinned (1.13.27 and upstream master, GlobalOpConcurrencyLimitsCounter reads the
        # pools it knows before it makes the new one): on the pass that first sees a lane, both of two queued runs
        # of it start. When this fails, Dagster holds a new pool at once and root ADR-0630 §3's note can go.
        self.assertEqual(len(dequeued([], [("first", self.ONBID, "job"), ("second", self.ONBID, "sensor")],
                                      seen=False)), 2)

    def run_costs(self):
        """What each run holds of the database at worst: a lane's run, its
        worker's connections and its command's ledger pool as the contract declares it (sequential by default, a
        concurrent lane its width plus one up to concurrent_max, none for a ledgerless lane); the maintenance's."""
        _, collect_lane = load()
        platform = collect_lane.contract()
        queue = platform["dagster"]["run_queue"]
        pool = json.loads((PLATFORM / "config" / "ledger-database.contract.json").read_text(encoding="utf-8"))["publisher_pool"]
        lanes = platform["collect"]["lanes"]
        self.assertLessEqual(set(queue["concurrent_lanes"]) | set(queue["ledgerless_lanes"]), set(lanes))
        self.assertFalse(set(queue["concurrent_lanes"]) & set(queue["ledgerless_lanes"]))

        def lane_pool(job_id):
            if job_id in queue["ledgerless_lanes"]:
                return 0
            width = queue["concurrent_lanes"].get(job_id)
            return pool["sequential"] if width is None else min(max(width + 1, pool["sequential"]), pool["concurrent_max"])

        costs = {job_id: queue["worker_connections"] + lane_pool(job_id) for job_id in lanes}
        costs["lakehouse maintenance"] = queue["maintenance_connections"]
        database = platform["database"]
        budget = database["max_connections"] - database["reserved_connections"] - sum(client_most(platform).values())
        return costs, budget

    def test_the_queue_limit_is_the_most_runs_that_fit_beside_every_other_login(self):
        # Every login to the instance in one budget (database.connection_budget, coordinator 2026-12-20): the runs'
        # worst case at the queue's limit, every other client at its most and the reserved ones stay within
        # max_connections, and one run more would not.
        costs, budget = self.run_costs()
        worst = sorted(costs.values(), reverse=True)
        limit = aws_concurrency()["runs"]["max_concurrent_runs"]
        self.assertLessEqual(sum(worst[:limit]), budget, "the limit's worst case fits")
        self.assertGreater(sum(worst[:limit + 1]), budget, "one run more would not: the limit is the most that fits")
        self.assertEqual((limit, budget, sum(worst[:limit])), (12, 77, 75))

    def test_each_pool_in_the_budget_is_where_its_code_or_task_sets_it(self):
        # A pool grown where it is set, without its share here, would pass the budget unseen.
        clients = load()[1].contract()["database"]["connection_budget"]["clients"]
        root = PLATFORM.parents[1]

        def text(path):
            return (root / path).read_text(encoding="utf-8")

        pinned = {
            "gongzzang_api": (r"\.max_connections\((\d+)\)", "products/gongzzang/services/gongzzang-api/src/startup.rs"),
            "gongzzang_web": (r"DB_POOL_MAX = (\d+);", "products/gongzzang/apps/web/lib/session/db.ts"),
            "staff_identity_api": (r"\.max_connections\((\d+)\)\s*\.connect_lazy",
                                   "platforms/identity-platform/services/identity-api/src/state.rs"),
            "staff_dawneer": (r"\.max_connections\((\d+)\)", "consoles/dawneer/server/src/main.rs"),
            "listing_api": (r"PgPoolOptions::new\(\)\s*(?://[^\n]*\s*)?\.max_connections\((\d+)\)",
                            "platforms/foundation-platform/services/foundation-listing-api/src/lib.rs"),
            "member_api": (r"PgPoolOptions::new\(\)\s*(?://[^\n]*\s*)?\.max_connections\((\d+)\)",
                           "platforms/foundation-platform/services/foundation-member-api/src/lib.rs"),
        }
        for name, (pattern, path) in pinned.items():
            self.assertEqual(re.findall(pattern, text(path)), [str(clients[name]["per_task"])], name)
        # The services whose pool their task sets read the budget itself.
        for name, variable, stack in (("zitadel", "ZITADEL_DATABASE_POSTGRES_MAXOPENCONNS", "identity.tf"),
                                      ("staff_foundation_api", "FOUNDATION_PLATFORM_DB_MAX_CONNECTIONS", "staff.tf")):
            self.assertIn(f'{{ name = "{variable}", value = tostring(local.contract.database.connection_budget.clients.'
                          f'{name}.per_task) }}', (PLATFORM / "infra" / "aws" / stack).read_text(encoding="utf-8"), name)
        # A client counted at one task runs as one: no autoscaling entry gives it more.
        platform = load()[1].contract()
        for name in ("listing_api", "member_api", "gongzzang_app", "staff"):
            self.assertNotIn("scaling", platform[name].get("service", {}), name)

    def test_runs_past_the_limit_wait_in_the_queue(self):
        _, collect_lane = load()
        lanes = sorted(switched(collect_lane, collect_lane.contract()["collect"]["lanes"]))
        limit = aws_concurrency()["runs"]["max_concurrent_runs"]
        self.assertGreater(len(lanes), limit)
        started = dequeued([], [(job_id, job_id, "job") for job_id in lanes])
        self.assertEqual(len(started), limit, "the next run waits")
        self.assertLessEqual(set(started), set(lanes))

if __name__ == "__main__":
    unittest.main()
