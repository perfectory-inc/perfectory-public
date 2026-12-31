"""A Silver lane by edition (orchestration/foundation_dagster/edition_lane.py, W144).

A lane whose source comes in editions (config/aws-platform.contract.json collect.lanes.<id>.editions: the VWorld land
lanes) is three steps of one command: its editions (the ones its table lacks), each edition's export as a dynamic
partition of its own run, and its tables, which commit the exported editions oldest first. Before W144 one run exported
an edition's regions on a thread pool and looped over the editions itself.
"""
from __future__ import annotations

import copy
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

from fake_aws import fake_boto3  # noqa: E402
from foundation_dagster import collect_lane  # noqa: E402

CONTRACT = collect_lane.contract()
JOB_ID = "silver_refresh_land_use_plan"


@unittest.skipIf(dagster is None, "Dagster is not installed here")
class ALaneByEdition(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        from test_dagster_aws_collectors import load

        cls.module, cls.collect_lane = load()
        from foundation_dagster import edition_lane

        cls.edition_lane = edition_lane
        cls.lane = cls.collect_lane.contract()["collect"]["lanes"][JOB_ID]
        cls.repository = cls.module.defs.get_repository_def()
        cls.graph = cls.repository.asset_graph
        cls.declaration = cls.collect_lane.lakekeeper_declaration()
        cls.tables = cls.module.lane_keys(JOB_ID, cls.lane, cls.declaration)

    def test_only_the_land_lanes_come_in_editions(self):
        by_edition = sorted(job for job, lane in CONTRACT["collect"]["lanes"].items() if lane.get("editions"))
        self.assertTrue(by_edition)
        # Which lanes are land lanes is the Rust lane contracts' (land_tests every_land_lane_on_aws_runs_by_edition).
        self.assertTrue(all(CONTRACT["collect"]["lanes"][job]["command"] == "run-silver-refresh" for job in by_edition))
        self.assertIn("editions_reason", CONTRACT["collect"])

    def test_the_exports_are_one_dynamic_partition_per_edition_and_in_no_pool(self):
        exports = self.graph.get(self.edition_lane.exports_key(JOB_ID))
        self.assertEqual(exports.partitions_def, dagster.DynamicPartitionsDefinition(name=f"{JOB_ID}_editions"))
        self.assertIsNone(self.graph.get(self.edition_lane.editions_key(JOB_ID)).partitions_def)
        # The editions export side by side, each in its own run; the commit is the lane's, one at a time.
        node = self.repository.assets_defs_by_key[self.edition_lane.exports_key(JOB_ID)]
        self.assertIsNone(node.op.pool)
        table = self.repository.assets_defs_by_key[self.tables[0]]
        self.assertEqual(table.op.pool, self.collect_lane.pool(JOB_ID, self.lane))

    def test_the_tables_commit_every_export_and_the_editions_read_the_inputs(self):
        exports = self.edition_lane.exports_key(JOB_ID)
        for table in self.tables:
            self.assertEqual(set(self.graph.get(table).parent_keys), {exports})
            self.assertIsInstance(self.graph.get_partition_mapping(table, exports), dagster.AllPartitionMapping)
        # The graph is load()'s, every lane's pause cleared.
        unpaused = copy.deepcopy(CONTRACT)
        for lane in unpaused["collect"]["lanes"].values():
            lane.pop("paused", None)
        inputs, _ = self.module.lane_inputs(JOB_ID, self.lane, unpaused, None, self.declaration)
        self.assertTrue(inputs)
        self.assertEqual(set(self.graph.get(self.edition_lane.editions_key(JOB_ID)).parent_keys), set(inputs))

    def test_a_commit_takes_only_the_owed_editions_exported_at_the_exports_version(self):
        instance = dagster.DagsterInstance.ephemeral()
        version = self.module.lane_code_version(JOB_ID, self.lane, self.declaration)
        tag = self.edition_lane.CODE_VERSION_TAG
        owed = ["20990101", "20990201", "20990301"]
        instance.report_runless_asset_event(dagster.AssetMaterialization(
            asset_key=self.edition_lane.editions_key(JOB_ID), metadata={"editions": owed}))
        instance.add_dynamic_partitions(f"{JOB_ID}_editions", [*owed, "20981201"])
        for edition, rows, at in (("20990101", 7, version), ("20990201", None, version), ("20990301", 9, "older"),
                                  ("20981201", 3, version)):
            rejected = {"rejected_row_reasons": {"pnu_length_17": 2},
                        "unread_values": {"area_m2": {"written": 9, "unread": 1}}} if edition == "20990101" else {}
            instance.report_runless_asset_event(dagster.AssetMaterialization(
                asset_key=self.edition_lane.exports_key(JOB_ID), partition=edition,
                metadata={"rows": rows, "handoffs": [f"work/x/{edition}.parquet"], **rejected}, tags={tag: at}))
        # 20990301 exported before a rebuild (its handoffs may be gone); 20981201 the table holds. What an export's
        # regions rejected, by reason, and the cells they read go to the commit with its rows, for the release's row account.
        owed_exports = {"20990101": {"rows": 7, "rejected_row_reasons": {"pnu_length_17": 2},
                                     "unread_values": {"area_m2": {"written": 9, "unread": 1}}},
                        "20990201": {"rows": None, "rejected_row_reasons": {}, "unread_values": {}}}
        self.assertEqual(self.edition_lane.exported(instance, JOB_ID, version), owed_exports)
        env = self.edition_lane.commit_environment(instance, JOB_ID, self.lane, version)
        prefix = self.lane["env_prefix"]
        self.assertEqual(env[f"{prefix}_STEP"], "commit")
        self.assertEqual(json.loads(env[f"{prefix}_EXPORTED"]), owed_exports)
        other = CONTRACT["collect"]["lanes"]["silver_refresh_building_register_units"]
        self.assertEqual(self.edition_lane.commit_environment(instance, "silver_refresh_building_register_units",
                                                              other, version), {})
        # What the plan still asks an export of: the listed edition the older code exported.
        self.assertEqual(self.edition_lane.unexported(instance, JOB_ID, version), ["20990301"])

    def test_only_an_approved_run_lists_what_the_new_code_version_owes(self):
        # Without the approval neither step runs its command: the commit they feed is held too.
        table, tags = self.tables[0], {collect_lane.APPROVED_TAG: "by hand"}
        instance = dagster.DagsterInstance.ephemeral()
        rebuild = self.module.edition_rebuild(JOB_ID, self.lane, CONTRACT, self.tables)

        def given(run_tags):
            return rebuild(mock.Mock(instance=instance, run=mock.Mock(tags=run_tags)))

        self.assertEqual(given(tags), {}, "never settled: everything is new")

        @dagster.asset(key=table, code_version="the code before")
        def settled():
            return dagster.MaterializeResult(metadata={"outcome": "changed"})

        self.assertTrue(dagster.materialize([settled], instance=instance).success)
        now = self.collect_lane.asset_code_version(self.lane, table)
        self.assertEqual(given(tags), {self.module.code_change.REBUILD_ENV: now})
        self.assertIsNone(given({}), "held")
        # An export reads its edition under what it was listed under: the daily changes it holds are those the table lacks.
        for under in (given(tags), {}):
            listed, _ = self.run_step(self.edition_lane.editions_key(JOB_ID), {"editions": ["20990101"]},
                                      instance=instance, rebuild=under)
            exported, _ = self.run_step(self.edition_lane.exports_key(JOB_ID), {"edition": "20990101", "handoffs": ["k"]},
                                        partition="20990101", instance=instance)
            for env in (listed, exported):
                self.assertEqual({name: env[name] for name in env if name == self.module.code_change.REBUILD_ENV}, under)

    def test_a_rebuild_moves_the_exports_version_and_exports_nothing_by_itself(self):
        # Owner 2026-12-17: every edition again is a national run, which a person starts with the approval.
        self.assertEqual(self.edition_lane.export_condition().get_label(), "new_or_failed_listed_again")
        def version(rebuilds, code):
            with mock.patch.object(self.collect_lane, "rebuilds", return_value=rebuilds), \
                    mock.patch.object(self.collect_lane.code_versions, "of", return_value=code):
                return self.module.lane_code_version(JOB_ID, self.lane, self.declaration)

        before = version({}, "v1")
        self.assertEqual(before, version({"silver.other": "r1"}, "v1"))
        self.assertNotEqual(before, version({self.declaration["lanes"][JOB_ID]["write"][0]: "r1"}, "v1"))
        # Nor is what one code version exported another's: a commit waits for the edition's export under its own.
        self.assertNotEqual(before, version({}, "v2"))

    def run_step(self, key, summary, partition=None, instance=None, rebuild=None, tags=None):
        """Materializes the lane's `key` with the command's report `summary`; the environment it ran with."""
        instance = instance or dagster.DagsterInstance.ephemeral()
        captured = {}

        def launcher(context, launch_key):
            def launch(argv, env):
                captured.update(env)
                return self.collect_lane.Report(outcome="changed", summary=summary)
            return launch

        assets, _, _ = self.edition_lane.definitions(
            JOB_ID, self.lane, CONTRACT, None, [], None, lambda context: rebuild or {},
            dagster.AutomationCondition.eager(), launcher, None)
        if partition is not None:
            instance.add_dynamic_partitions(f"{JOB_ID}_editions", [partition])

        def fake_collect(job_id, run_id, secrets, parameters, vendor, log, launch, **_):
            return {"outcome": "changed", "report": launch(["publisher"], {})}

        # The Dagster image's test stage has no boto3; the step only hands its clients to the faked collect.
        with mock.patch.object(self.collect_lane, "collect", side_effect=fake_collect), \
                fake_boto3():
            result = dagster.materialize(assets, selection=[key], instance=instance, partition_key=partition, tags=tags)
        self.assertTrue(result.success)
        return captured, instance

    def test_the_editions_step_adds_each_new_edition_as_a_partition(self):
        instance = dagster.DagsterInstance.ephemeral()
        instance.add_dynamic_partitions(f"{JOB_ID}_editions", ["20990101"])
        env, _ = self.run_step(self.edition_lane.editions_key(JOB_ID),
                               {"editions": ["20990101", "20990201"], "left_out": {"silver.t": ["20990301 regions=97"]}},
                               instance=instance)
        self.assertEqual(self.edition_lane.said(instance, JOB_ID, "left_out"), "20990301 regions=97")
        self.assertEqual(env[f"{self.lane['env_prefix']}_STEP"], "editions")
        self.assertEqual(instance.get_dynamic_partitions(f"{JOB_ID}_editions"), ["20990101", "20990201"])

    def test_the_editions_step_reads_the_older_editions_a_person_named(self):
        key, name = self.edition_lane.editions_key(JOB_ID), f"{self.lane['env_prefix']}_PAST_EDITIONS"
        env, _ = self.run_step(key, {"editions": []}, tags={self.collect_lane.PAST_EDITIONS_TAG: "20981201"})
        self.assertEqual(env[name], "20981201")
        env, _ = self.run_step(key, {"editions": []})
        self.assertNotIn(name, env)

    def test_an_export_runs_its_partitions_edition_and_records_its_handoffs(self):
        summary = {"edition": "20990101", "rows": 5, "handoffs": ["work/x/a.parquet"]}
        env, instance = self.run_step(self.edition_lane.exports_key(JOB_ID), summary, partition="20990101")
        prefix = self.lane["env_prefix"]
        self.assertEqual((env[f"{prefix}_STEP"], env[f"{prefix}_EDITION"]), ("export", "20990101"))
        export = self.edition_lane.latest(instance, self.edition_lane.exports_key(JOB_ID), "20990101")
        self.assertEqual((export.metadata["rows"].value, export.metadata["handoffs"].value), (5, ["work/x/a.parquet"]))

    def test_an_export_that_reports_another_edition_fails(self):
        with self.assertRaises(dagster.Failure):
            self.run_step(self.edition_lane.exports_key(JOB_ID), {"edition": "20990201", "handoffs": ["k"]},
                          partition="20990101")


if __name__ == "__main__":
    unittest.main()
