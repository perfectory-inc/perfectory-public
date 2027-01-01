"""The map tile bakes as the four assets (orchestration/foundation_dagster/tile_lane.py, W135 T4c).

A tile lane (config/aws-platform.contract.json collect.lanes.<id> with a `tiles` block) is four assets of the AWS code
location, every run of them the lane's: `tiles/<unit>/inputs` observed once a table it reads moved, `partitions` one prefix
each (a dynamic partition per 시도 the served head holds), `merged` of every prefix with its blocking check `gated`,
and `release`. Only the merge and the release are in the lane's pool: they write the unit's one release.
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
class TheFourAssets(unittest.TestCase):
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

    def test_the_parcel_lane_is_a_tile_lane_of_the_publisher(self):
        lane = CONTRACT["collect"]["lanes"][JOB_ID]
        self.assertEqual((lane["command"], lane["tiles"]["unit"], lane["database"]), ("run-tile-step", "parcels", "publisher"))
        self.assertEqual(lane["environment"]["UNIT"], lane["tiles"]["unit"])
        self.assertEqual(lane["env_prefix"], "FOUNDATION_PLATFORM_LAKEHOUSE_TILE_BAKE")
        self.assertEqual((lane["task"]["image"], lane["task"]["cpu_architecture"]), ("tiles", "ARM64"))

    def test_its_assets_are_the_four_and_no_lane_asset(self):
        keys = {key.to_user_string() for key in self.graph.get_all_asset_keys()}
        self.assertTrue({f"tiles/parcels/{part}" for part in ("inputs", "partitions", "merged", "release", "address")} <= keys)
        self.assertNotIn(f"collect/{JOB_ID}", keys)
        self.assertEqual(self.module.lane_keys(JOB_ID, self.lane, {"lanes": {}}), self.tile_lane.keys(self.lane))

    def test_the_address_readdresses_when_the_contract_s_tile_address_changes(self):
        address = self.graph.get(self.key("address"))
        self.assertEqual(address.code_version, "https://api.perfectory.io/v1/tiles")
        self.assertEqual(address.automation_condition.get_label(), "new_or_address_changed")
        self.assertIn("code_changed", {child.get_label() for child in address.automation_condition.children})
        z, x, y = (int(part) for part in self.tile_lane.gateway()["proof_tile"].split("/"))
        self.assertTrue(z <= 30 and x < 2 ** z and y < 2 ** z)
        env = self.tile_lane.step_environment(self.lane, "address", "run", tile="14/1/2")
        self.assertEqual(env["FOUNDATION_PLATFORM_LAKEHOUSE_TILE_BAKE_STEP_TILE"], "14/1/2")
        self.assertEqual(env["FOUNDATION_PLATFORM_LAKEHOUSE_TILE_BAKE_PUBLIC_TILES_BASE_URL"], address.code_version)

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
        # W135: a failed merge or release asks again at the lane's cron once every prefix is there; eager alone waited
        # for a prefix to move.
        for part in ("merged", "release"):
            condition = self.graph.get(self.key(part)).automation_condition
            self.assertEqual(condition.get_label(), "eager_or_failed_retry_deps_ready")
            labels = {child.get_label() for child in condition.children}
            self.assertIn("failed_and_cron_ticked_deps_ready", labels)

    def test_the_merge_takes_every_prefix_and_its_gate_blocks_the_release(self):
        merged = self.graph.get(self.key("merged"))
        self.assertEqual(set(merged.parent_keys), {self.key("partitions")})
        mapping = self.graph.get_partition_mapping(self.key("merged"), self.key("partitions"))
        self.assertIsInstance(mapping, dagster.AllPartitionMapping)
        [check_key] = self.graph.get_check_keys_for_assets({self.key("merged")})
        check = self.graph.get_check_spec(check_key)
        self.assertEqual((check.name, check.blocking), ("gated", True))
        self.assertEqual(set(self.graph.get(self.key("release")).parent_keys), {self.key("merged")})

    def test_a_change_of_the_prefix_shape_re_materializes_every_prefix(self):
        """the prefixes' code version is the digest of what a prefix keeps beside its archive, of the recipe it is baked
        under and of the handoff its step writes, so a release that renames the summary (#2370) or changes a tippecanoe
        argument asks for every prefix again, baked once approved (lanes.tile_hold); the code location's image holds every file, or its digest would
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
        # recipes, and the merge refuses those.
        source = PLATFORM / "crates" / "foundation-publisher-tiles" / "src"
        for argument in ('"--no-tile-size-limit"', '"-makevalid"', '"--coalesce"'):
            named = {path.name for path in source.glob("*.rs")
                     if not path.stem.endswith("_tests") and argument in path.read_text(encoding="utf-8")}
            with self.subTest(argument=argument):
                self.assertEqual(len(named), 1)
                self.assertTrue(any(shape.endswith("/" + min(named)) for shape in self.tile_lane.PARTITION_SHAPE), named)
        # What a prefix keeps is named in the shape file alone: a name kept elsewhere would change no code version.
        tiles = PLATFORM / "crates" / "foundation-publisher-tiles" / "src"
        shape = (tiles / "lakehouse_tile_bake_cache.rs").read_text(encoding="utf-8")
        for name in ("served-summary.json", '".ids"', '".gate.json"', "const CACHE_ROOT"):
            named = {path.name for path in tiles.glob("*.rs") if name in path.read_text(encoding="utf-8")}
            with self.subTest(name=name):
                self.assertIn(name, shape)
                self.assertEqual(named, {"lakehouse_tile_bake_cache.rs"})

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

    def test_only_the_merge_and_the_release_are_in_the_lane_s_pool(self):
        pool = self.collect_lane.pool(JOB_ID, self.lane)
        pools = {part: self.graph.get(self.key(part)).pools for part in ("partitions", "merged", "release")}
        self.assertEqual(pools, {"partitions": set(), "merged": {pool}, "release": {pool}})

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
    """the vendor's short pairs on the tile derivatives bucket, scoped to the unit's
    releases and cache; the gateways' addresses from their contract; the lane actor from this contract. No slot."""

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

    def test_the_prefixes_are_the_unit_s_releases_and_cache_as_the_publisher_names_them(self):
        domain = (PLATFORM / "crates" / "catalog-domain" / "src" / "serving_publication.rs").read_text(encoding="utf-8")
        cache = (PLATFORM / "crates" / "foundation-publisher-tiles" / "src" / "lakehouse_tile_bake_cache.rs").read_text(
            encoding="utf-8")
        self.assertIn(f'pub const STATIC_RELEASE_OBJECT_ROOT: &str = "{self.collect_lane.TILE_RELEASE_ROOT}";', domain)
        self.assertIn('format!("{}-{release_id}", unit_key.trim())', domain)
        self.assertIn('const CACHE_ROOT: &str = "tiles";', cache)
        self.assertIn('&format!("partitions/{prefix}/', cache)
        self.assertIn('&format!("merged/', cache)
        edited = json.loads((PLATFORM / "config" / "r2-connections.contract.json").read_text(encoding="utf-8"))[
            "map_edit_gateway"]["units"]
        for job_id, lane in CONTRACT["collect"]["lanes"].items():
            if "tiles" in lane:
                unit = lane["tiles"]["unit"]
                with self.subTest(lane=job_id):
                    self.assertEqual(lane["tiles"]["r2_prefixes"],
                                     [f"{self.collect_lane.TILE_RELEASE_ROOT}/{unit}-", f"tiles/{unit}/merged/"])
                    self.assertEqual(lane["tiles"]["work_prefix"], f"tiles/{unit}/partitions/")
                    # The gateway's lane token for a unit the gateway takes edits of (map_edit_gateway.units), minted
                    # by OpenTofu (collect.minted_source_secrets): nothing a person places. A unit nobody edits (the
                    # regulation zones) holds none, so its release records no fold.
                    self.assertEqual(lane["secrets"], [self.collect_lane.MAP_EDIT_WRITE_TOKEN] if unit in edited else [])
                    self.assertIn(self.collect_lane.MAP_EDIT_WRITE_TOKEN, CONTRACT["collect"]["minted_source_secrets"])

    def test_the_run_gets_both_pairs_with_their_renewal_the_gateways_and_the_actor(self):
        refresh = {role: f"renew {role}" for role in self.collect_lane.TILE_ROLES}
        env = self.collect_lane.tile_environment(self.lane, self.CREDENTIALS, refresh)
        self.assertEqual(env["FOUNDATION_PLATFORM_R2_TILE_DERIVATIVES_BUCKET"], "foundation-platform-tile-derivatives-prod")
        self.assertEqual(env["FOUNDATION_PLATFORM_R2_TILE_DERIVATIVES_PREFIX"], "gold/vector-tiles/releases")
        self.assertEqual(env["FOUNDATION_PLATFORM_R2_TILE_DERIVATIVES_ENDPOINT"], "https://acct.r2.cloudflarestorage.com")
        self.assertEqual((env["FOUNDATION_PLATFORM_TILE_DERIVATIVES_WRITER_ACCESS_KEY_ID"],
                          env["FOUNDATION_PLATFORM_TILE_DERIVATIVES_WRITER_SESSION_TOKEN"],
                          env["FOUNDATION_PLATFORM_TILE_DERIVATIVES_WRITER_CREDENTIAL_PROCESS"]), ("w", "wt", "renew tile_writer"))
        self.assertEqual((env["FOUNDATION_PLATFORM_TILE_DERIVATIVES_READER_ACCESS_KEY_ID"],
                          env["FOUNDATION_PLATFORM_TILE_DERIVATIVES_READER_CREDENTIAL_PROCESS"]), ("r", "renew tile_reader"))
        self.assertEqual(self.collect_lane.map_edit_environment(self.lane)["FOUNDATION_PLATFORM_MAP_EDIT_GATEWAY_BASE_URL"],
                         "https://api.perfectory.io/v1/map-edits")
        self.assertEqual(self.collect_lane.map_edit_environment({"secrets": []}), {})
        # The ledger lane holds the gateway's reader token, not its writer, and reads the edits there too.
        lanes = CONTRACT["collect"]["lanes"]
        self.assertEqual(self.collect_lane.map_edit_environment(lanes["map_edit_ledger"]),
                         {"FOUNDATION_PLATFORM_MAP_EDIT_GATEWAY_BASE_URL": "https://api.perfectory.io/v1/map-edits"})
        self.assertEqual(self.collect_lane.map_edit_environment(lanes["map_edit_stale"]), {})
        self.assertEqual(env["FOUNDATION_PLATFORM_LAKEHOUSE_TILE_BAKE_OPERATOR_STAFF_ID"],
                         CONTRACT["collect"]["tile_lane_actor_id"])
        with self.assertRaises(self.collect_lane.RunFailed):
            self.collect_lane.tile_environment(self.lane, {"account_id": "acct"}, refresh)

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
        self.assertEqual(env, {"FOUNDATION_PLATFORM_LAKEHOUSE_TILE_BAKE_STEP": "partition",
                               "FOUNDATION_PLATFORM_LAKEHOUSE_TILE_BAKE_STEP_RUN_ID": "run-1",
                               "FOUNDATION_PLATFORM_LAKEHOUSE_TILE_BAKE_PUBLIC_TILES_BASE_URL":
                                   "https://api.perfectory.io/v1/tiles",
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
