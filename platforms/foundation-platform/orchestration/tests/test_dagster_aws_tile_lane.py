"""The map tile bakes as three assets (orchestration/foundation_dagster/tile_lane.py).

A tile lane (config/aws-platform.contract.json collect.lanes.<id> with a `tiles` block) is three assets of the AWS code
location, every run of them the lane's: `tiles/<unit>/inputs` observed once a table it reads moved, `partitions` one prefix
each (a dynamic partition per 시도 the served head holds), and `merged` of every prefix: the map's changed squares. Only the
merge is in a pool, its map's: two lanes make the one map of the two boundaries.
"""
from __future__ import annotations

import json
import pathlib
import sys
import unittest
from unittest import mock

try:
    import dagster
except ImportError:  # pragma: no cover - the CI image has it
    dagster = None

PLATFORM = pathlib.Path(__file__).resolve().parents[2]
sys.path.insert(0, str(PLATFORM / "orchestration" / "tests"))

from foundation_dagster import collect_lane  # noqa: E402

CONTRACT = collect_lane.contract()
JOB_ID = "parcel_tile_bake"


@unittest.skipIf(dagster is None, "Dagster is not installed here")
class TheThreeAssets(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        from test_dagster_aws_collectors import load

        cls.module, cls.collect_lane = load()
        from foundation_dagster import tile_lane

        cls.tile_lane = tile_lane
        cls.lane = cls.collect_lane.contract()["collect"]["lanes"][JOB_ID]
        cls.repository = cls.module.defs.get_repository_def()
        cls.graph = cls.repository.asset_graph

    def key(self, part):
        return dagster.AssetKey(["tiles", "parcels", part])

    def test_the_parcel_lane_is_a_tile_lane(self):
        lane = CONTRACT["collect"]["lanes"][JOB_ID]
        self.assertEqual((lane["command"], lane["tiles"]["unit"]), ("run-tile-step", "parcels"))
        self.assertEqual(lane["env_prefix"], "FOUNDATION_PLATFORM_LAKEHOUSE_TILE_BAKE")
        self.assertEqual((lane["task"]["image"], lane["task"]["cpu_architecture"]), ("tiles", "ARM64"))

    def test_its_assets_are_the_three_and_no_lane_asset(self):
        keys = {key.to_user_string() for key in self.graph.get_all_asset_keys()}
        self.assertEqual({key for key in keys if key.startswith("tiles/parcels/")},
                         {f"tiles/parcels/{part}" for part in ("inputs", "partitions", "merged")})
        self.assertNotIn(f"collect/{JOB_ID}", keys)
        self.assertEqual(self.module.lane_keys(JOB_ID, self.lane, {"lanes": {}}), self.tile_lane.keys(self.lane))

    def test_the_inputs_and_the_prefixes_share_one_dynamic_partitioning(self):
        inputs, partitions = self.graph.get(self.key("inputs")), self.graph.get(self.key("partitions"))
        self.assertTrue(inputs.is_observable)
        for node in (inputs, partitions):
            self.assertIsInstance(node.partitions_def, dagster.DynamicPartitionsDefinition)
            self.assertEqual(node.partitions_def.name, f"{JOB_ID}_prefixes")
        self.assertIsNone(self.graph.get(self.key("merged")).partitions_def)
        # Observed by its sensor's one run, not by a condition judged per partition (none before the first one).
        self.assertIsNone(inputs.automation_condition)
        self.assertEqual(partitions.automation_condition.get_label(), "eager_failed_retry_or_code_changed")
        self.assertIn("code_changed", {child.get_label() for child in partitions.automation_condition.children})
        # A failed merge asks again at the lane's cron once every prefix is there; eager alone waited for one to move.
        condition = self.graph.get(self.key("merged")).automation_condition
        self.assertEqual(condition.get_label(), "eager_or_failed_retry_deps_ready")
        self.assertIn("failed_and_cron_ticked_deps_ready", {child.get_label() for child in condition.children})

    def test_the_merge_takes_every_prefix(self):
        merged = self.graph.get(self.key("merged"))
        self.assertEqual(set(merged.parent_keys), {self.key("partitions")})
        mapping = self.graph.get_partition_mapping(self.key("merged"), self.key("partitions"))
        self.assertIsInstance(mapping, dagster.AllPartitionMapping)

    def test_a_change_of_the_prefix_shape_re_materializes_every_prefix(self):
        """the prefixes' code version is the digest of the recipe it is baked under and of the handoff its step writes, so a
        release that changes a tippecanoe argument asks for every prefix again, baked once approved (lanes.tile_hold); the code location's image holds every file, or its digest would
        never move (served_handoff.rs was only in the code-versions stage until 2026-12-22)."""
        partitions = self.graph.get(self.key("partitions"))
        self.assertEqual(partitions.code_version, self.collect_lane.files_version(self.tile_lane.PARTITION_SHAPE))
        self.assertIsNotNone(partitions.code_version)
        dockerfile = (PLATFORM / "orchestration" / "deploy" / "Dockerfile.aws").read_text(encoding="utf-8")
        image = dockerfile[dockerfile.rindex("\nFROM "):]
        copied = [source for line in image.splitlines() if line.startswith("COPY ") and "--from=" not in line
                  for source in line.split()[1:-1]]
        for relative in self.tile_lane.PARTITION_SHAPE:
            self.assertTrue((PLATFORM / relative).is_file(), relative)
            self.assertTrue(any(relative == source or relative.startswith(source.rstrip("/") + "/") for source in copied),
                            relative)
        # Every argument is written in the recipe or its zoom rules: one written elsewhere would leave prefixes of two
        # recipes in one map.
        source = PLATFORM / "crates/publisher/foundation-publisher-tiles/src"
        for argument in ('"--no-tile-size-limit"', '"-makevalid"', '"--coalesce"'):
            named = {path.name for path in source.glob("*.rs")
                     if not path.stem.endswith("_tests") and argument in path.read_text(encoding="utf-8")}
            with self.subTest(argument=argument):
                self.assertEqual(len(named), 1)
                self.assertTrue(any(shape.endswith("/" + min(named)) for shape in self.tile_lane.PARTITION_SHAPE), named)

    def test_a_prefix_settled_under_the_new_code_frees_no_other_and_no_merge(self):
        instance, key = dagster.DagsterInstance.ephemeral(), self.key("partitions")
        now = self.graph.get(key).code_version

        def settle(prefix, version):
            instance.report_runless_asset_event(dagster.AssetMaterialization(
                asset_key=key, partition=prefix, tags={"dagster/code_version": version}))

        context = mock.Mock(instance=instance, run=mock.Mock(tags={}))
        hold = self.module.tile_hold(JOB_ID, self.lane, CONTRACT)
        settle("98", "the code before")
        settle("99", "the code before")
        self.assertEqual([hold(context, key, each) for each in (["98"], ["99"], ["98", "99"])], [now, now, now])
        settle("98", now)
        self.assertEqual([hold(context, key, each) for each in (["98"], ["99"], ["98", "99"])], [None, now, now])
        settle("99", now)
        self.assertIsNone(hold(context, key, ["98", "99"]))

    def test_the_merges_of_one_map_take_turns(self):
        lanes = self.tile_lane.tile_lanes(self.collect_lane.contract()["collect"]["lanes"])
        pools = {lane["tiles"]["unit"]: [self.graph.get(self.tile_lane.key(lane, part)).pools
                                         for part in ("partitions", "merged")] for lane in lanes.values()}
        self.assertEqual(pools, {"parcels": [set(), {"map/map_parcels"}], "zoning": [set(), {"map/map_zoning"}],
                                 "admin": [set(), {"map/map_places"}], "complex": [set(), {"map/map_places"}]})

    def test_the_merge_says_the_last_edit_any_prefix_holds(self):
        instance, asked = dagster.DagsterInstance.ephemeral(), []
        instance.add_dynamic_partitions(f"{JOB_ID}_prefixes", ["98", "99"])
        for prefix, through in (("98", 7), ("99", 0)):
            instance.report_runless_asset_event(dagster.AssetMaterialization(
                asset_key=self.key("partitions"), partition=prefix,
                metadata={"partition": {"prefix": prefix, "made_of": "0a", "edition": "1", "edits_through": through}},
                tags={"dagster/code_version": self.graph.get(self.key("partitions")).code_version}))

        def run(context, job_id, lane, platform, environment):
            asked.append(environment)
            return {"outcome": "changed", "report": mock.Mock(summary={"files": 2, "bytes": 5, "partitions": 2})}

        with mock.patch.object(self.tile_lane.task_lane, "run", side_effect=run), \
                mock.patch.object(self.tile_lane.collect_lane, "memory_facts", return_value={}):
            done = self.repository.get_job(self.module.lane_job_name(JOB_ID)).execute_in_process(instance=instance)
        [made] = done.asset_materializations_for_node(done.get_asset_materialization_events()[0].node_name)
        self.assertEqual(made.metadata["files"].value, 2)
        self.assertEqual([(each["FOUNDATION_PLATFORM_LAKEHOUSE_TILE_BAKE_STEP"],
                           each["FOUNDATION_PLATFORM_LAKEHOUSE_TILE_BAKE_STEP_EDITS_THROUGH"]) for each in asked],
                         [("merge", "7")])

    def test_every_run_carries_the_lane_s_tags(self):
        tags = self.collect_lane.run_tags(self.collect_lane.contract(), JOB_ID, self.lane)
        sensors = {sensor.name: sensor for sensor in self.repository.sensor_defs}
        self.assertEqual(sensors[f"{JOB_ID}_automation"].run_tags, tags)
        job = self.repository.get_job(self.module.lane_job_name(JOB_ID))
        self.assertEqual(job.run_tags, tags)
        self.assertEqual(self.repository.get_job(f"{JOB_ID}_inputs").run_tags, tags)

    def test_one_run_observes_every_prefix_once_a_table_it_reads_moved(self):
        """The served table's load materialized: one run, with no partition key, observes the served head's prefixes and
        adds them (before the first observation the lane has none, so the prefixes' conditions have partitions to
        judge); nothing moved since: no run."""
        sensors = {sensor.name: sensor for sensor in self.repository.sensor_defs}
        observe = sensors[f"{JOB_ID}_inputs"]
        read = [self.module.table_key(table) for table in collect_lane.lakekeeper_declaration()["lanes"][JOB_ID]["select"]]
        # Each is an asset of this location, so its load's materialization is seen here.
        self.assertTrue(set(read) <= self.graph.materializable_asset_keys)
        instance = dagster.DagsterInstance.ephemeral()

        def tick(cursor=None):
            context = dagster.build_multi_asset_sensor_context(
                monitored_assets=read, instance=instance, repository_def=self.repository, cursor=cursor)
            return observe(context), context.cursor

        asked, cursor = tick()
        self.assertIsNone(asked)
        instance.report_runless_asset_event(dagster.AssetMaterialization(asset_key=read[0]))
        asked, cursor = tick(cursor)
        self.assertIsNone(asked.partition_key)
        self.assertIsNone(tick(cursor)[0])
        self.assertEqual(observe.job.selection.resolve(self.graph), {self.key("inputs")})
        sensors = {sensor.name: sensor for sensor in self.repository.sensor_defs}
        self.assertNotIn(self.key("inputs"), sensors[f"{JOB_ID}_automation"].asset_selection.resolve(self.graph))


class ItsKeysAndSettingsAreDerivedNeverPlaced(unittest.TestCase):
    """What a tile lane writes is its map's place in the work store, which its run role reaches (infra/aws collect.tf); the
    map edit gateway's address is from its contract."""

    CREDENTIALS = {"account_id": "acct", "bucket": "foundation-platform-lakehouse-prod",
                   "tile_derivatives": {"bucket": "foundation-platform-tile-derivatives-prod",
                                        "writer": {"access_key_id": "w", "secret_access_key": "ws", "session_token": "wt",
                                                   "expiration": "2026-12-09T00:00:00Z"},
                                        "reader": {"access_key_id": "r", "secret_access_key": "rs", "session_token": "rt",
                                                   "expiration": "2026-12-09T00:00:00Z"}}}

    def setUp(self):
        from foundation_dagster import collect_lane

        self.collect_lane = collect_lane
        self.lane = CONTRACT["collect"]["lanes"][JOB_ID]

    @unittest.skipIf(dagster is None, "Dagster is not installed here")
    def test_a_lane_writes_its_map_and_the_edition_and_nothing_else(self):
        from foundation_dagster import tile_lane

        edited = json.loads((PLATFORM / "config" / "r2-connections.contract.json").read_text(encoding="utf-8"))[
            "map_edit_gateway"]["units"]
        for job_id, lane in tile_lane.tile_lanes(CONTRACT["collect"]["lanes"]).items():
            dataset, unit = tile_lane.map_of(lane), lane["tiles"]["unit"]
            with self.subTest(lane=job_id):
                self.assertEqual(lane["write_prefixes"],
                                 ["serving/edition.json", f"serving/{dataset}/", f"serving/{dataset}_baked/"])
                self.assertIn("FOUNDATION_PLATFORM_WORK_BUCKET", self.collect_lane.work_environment(CONTRACT, lane))
                # The gateway's lane token for a unit it takes edits of (map_edit_gateway.units), minted by OpenTofu
                # (collect.minted_source_secrets): nothing a person places. A unit nobody edits holds none.
                self.assertEqual(lane["secrets"], [self.collect_lane.MAP_EDIT_WRITE_TOKEN] if unit in edited else [])
                self.assertIn(self.collect_lane.MAP_EDIT_WRITE_TOKEN, CONTRACT["collect"]["minted_source_secrets"])

    def test_only_a_lane_with_a_token_of_the_map_edit_gateway_gets_its_address(self):
        address = {"FOUNDATION_PLATFORM_MAP_EDIT_GATEWAY_BASE_URL": "https://api.perfectory.io/v1/map-edits"}
        lanes = CONTRACT["collect"]["lanes"]
        self.assertEqual(self.collect_lane.map_edit_environment(self.lane), address)
        self.assertEqual(self.collect_lane.map_edit_environment({"secrets": []}), {})
        # The ledger lane holds the gateway's reader token, not its writer, and reads the edits there too.
        self.assertEqual(self.collect_lane.map_edit_environment(lanes["map_edit_ledger"]), address)
        self.assertEqual(self.collect_lane.map_edit_environment(lanes["map_edit_stale"]), {})

    def test_a_lane_that_only_reads_the_map_s_lists_gets_the_reader_and_any_other_none(self):
        refresh = {role: f"renew {role}" for role in self.collect_lane.TILE_ROLES}
        self.assertEqual(self.collect_lane.tile_environment({"env_prefix": "X"}, {"account_id": "acct"}, refresh), {})
        reads = {**self.CREDENTIALS, "tile_derivatives": {**self.CREDENTIALS["tile_derivatives"], "writer": None}}
        env = self.collect_lane.tile_environment({"env_prefix": "X"}, reads, refresh)
        self.assertEqual(env["FOUNDATION_PLATFORM_TILE_DERIVATIVES_READER_CREDENTIAL_PROCESS"], "renew tile_reader")
        self.assertEqual([name for name in env if "WRITER" in name or name.startswith("X_")], [])

    def test_the_renewal_answers_each_tile_pair(self):
        for role, pair in (("tile_writer", "writer"), ("tile_reader", "reader")):
            answer = self.collect_lane.credential_process_answer(self.CREDENTIALS, role)
            held = self.CREDENTIALS["tile_derivatives"][pair]
            self.assertEqual((answer["AccessKeyId"], answer["SessionToken"]), (held["access_key_id"], held["session_token"]))
        self.assertIn("tile_reader", self.collect_lane.credential_process("j", "r", "tile_reader"))


@unittest.skipIf(dagster is None, "Dagster is not installed here")
class TheStepsAreTheCommand(unittest.TestCase):
    def setUp(self):
        from foundation_dagster import collect_lane
        from foundation_dagster import tile_lane

        self.collect_lane, self.tile_lane = collect_lane, tile_lane
        self.lane = CONTRACT["collect"]["lanes"][JOB_ID]

    def test_a_step_s_settings_are_under_the_lane_s_prefix(self):
        env = self.tile_lane.step_environment(self.lane, "partition", "run-1", prefix="11")
        self.assertEqual(env, {"FOUNDATION_PLATFORM_LAKEHOUSE_TILE_BAKE_UNIT": "parcels",
                               "FOUNDATION_PLATFORM_LAKEHOUSE_TILE_BAKE_STEP": "partition",
                               "FOUNDATION_PLATFORM_LAKEHOUSE_TILE_BAKE_STEP_RUN_ID": "run-1",
                               "FOUNDATION_PLATFORM_LAKEHOUSE_TILE_BAKE_STEP_PREFIX": "11"})

    def test_the_inputs_step_s_versions_are_read_from_its_line(self):
        printed = "\n".join(["starting", 'tile-inputs-json {"table":"gold.parcel_boundary","snapshot":"9",'
                              '"prefixes":{"11":"rows:3;digest_sum:7","26":"rows:1;digest_sum:2"}}',
                              "foundation-job-outcome unchanged"])
        done = mock.Mock(returncode=0, stdout=printed)
        logged = []
        with mock.patch.object(self.tile_lane.subprocess, "run", return_value=done):
            report = self.tile_lane.plain_launch(logged.append, {})(["publisher", "run-tile-step"], {})
        self.assertEqual((report.outcome, report.failed), ("unchanged", None))
        self.assertEqual(self.tile_lane.versions(mock.Mock(), report.summary), {"11": "rows:3;digest_sum:7", "26": "rows:1;digest_sum:2"})
        self.assertEqual(len(logged), 3)

    def test_an_inputs_step_that_reported_no_prefix_fails(self):
        for summary in (None, {}, {"prefixes": {}}, {"prefixes": []}):
            context = mock.Mock()
            with self.subTest(summary=summary), self.assertRaisesRegex(dagster.Failure, "no prefix version"):
                self.tile_lane.versions(context, summary)
            # Not retried as a run either: the same step reports the same nothing (SSOT item 23).
            context.instance.add_run_tags.assert_called_once_with(context.run.run_id, self.collect_lane.NO_RUN_RETRY)

    def test_a_failed_command_is_a_failed_report(self):
        done = mock.Mock(returncode=3, stdout="")
        with mock.patch.object(self.tile_lane.subprocess, "run", return_value=done):
            report = self.tile_lane.plain_launch(lambda _: None, {})(["publisher"], {})
        self.assertEqual(report.failed, "the command exited 3")


if __name__ == "__main__":
    unittest.main()
