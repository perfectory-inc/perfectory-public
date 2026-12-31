"""What a lane's command found out about its own run is judged by one check every lane of that command carries
(orchestration/foundation_dagster/findings.py).

In process with Dagster 1.13 (skipped where Dagster is not installed): an asset carrying the check reports, run after
run, the `findings` its command would put in its outcome's summary; what the check judged is read back.
- a run that reports none judges it not;
- served_matches_gold warns when a verified 시도's served sample differs from its Gold;
- base_pins_held warns when a versions build's inputs no longer held a pin its base recorded, and passes when it lost none.
Snapshots here are made up.
"""

import datetime
import importlib.util
import pathlib
import unittest

AWS = pathlib.Path(__file__).resolve().parents[1] / "foundation_dagster"

try:
    import dagster
except ImportError:  # pragma: no cover - the default runner has no Dagster
    dagster = None


@unittest.skipIf(dagster is None, "Dagster is not installed here")
class ACheckJudgesWhatARunFound(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        spec = importlib.util.spec_from_file_location("aws_findings", AWS / "findings.py")
        cls.findings = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(cls.findings)

    def setUp(self):
        self.instance = dagster.DagsterInstance.ephemeral()
        self.addCleanup(self.instance.dispose)
        self.key = dagster.AssetKey(["collect", "x_export"])
        self.reported = {}

    def judged(self, found, lane):
        """(passed, severity) of the check of one run of `lane` whose summary reports `found`."""
        self.reported["summary"] = {self.findings.SUMMARY_KEY: found}
        result = dagster.materialize([lane], instance=self.instance, raise_on_error=False)
        [verdict] = [event.asset_check_evaluation_data for event in result.all_events
                     if event.event_type_value == "ASSET_CHECK_EVALUATION"]
        return verdict.passed, verdict.severity.value

    def test_a_run_that_reports_no_finding_judges_none(self):
        self.assertEqual(self.findings.results(self.key, None), [])
        self.assertEqual(self.findings.results(self.key, {"rows": 3}), [])
        self.assertEqual(self.findings.results(self.key, {self.findings.SUMMARY_KEY: {}}), [], "a run that serves nothing")

    def test_a_load_that_left_a_file_out_ends_failed_with_its_tables_materialized(self):
        # Coordinator 2026-12-22: one bad file stopped every file of its lane.
        findings, reported = self.findings, self.reported
        key = dagster.AssetKey(["iceberg", "silver", "x"])
        for command in (*findings.LOAD_COMMANDS, findings.ROSTER_COMMAND, findings.FACTS_COMMAND, findings.PAPERS_COMMAND):
            self.assertEqual([(spec.name, spec.blocking) for spec in findings.load_specs(key, command)],
                             [(findings.LOAD_CLEAN, True)] + [(findings.LOAD_ON_TIME, False)] * (
                                 command in findings.LOAD_COMMANDS))
            self.assertEqual(findings.specs(key, command), [], "the contract step's, so the tables are published first")
        self.assertEqual([[spec.name for spec in findings.load_specs(key, findings.VERSIONS_COMMAND, cut)] for cut in (False, True)],
                         [[], [findings.LOAD_CLEAN]])

        @dagster.multi_asset(specs=[dagster.AssetSpec(key)], check_specs=findings.load_specs(key, findings.LOAD_COMMANDS[0]))
        def load():
            yield dagster.MaterializeResult(asset_key=key)
            yield from findings.load_results(key, reported["summary"])

        reported["summary"] = {findings.SUMMARY_KEY: {"to_see": {}, "late": {}}}
        self.assertTrue(dagster.materialize([load], instance=self.instance).success)
        held = {"railway_station": ["a.csv: not loaded: 185 rows"], "port": ["b.csv: not loaded: its header"]}
        reported["summary"] = {findings.SUMMARY_KEY: {"to_see": held, "late": {}}}
        result = dagster.materialize([load], instance=self.instance, raise_on_error=False)
        self.assertFalse(result.success)
        self.assertEqual(len(result.asset_materializations_for_node("load")), 1, "what loaded starts what reads it")
        clean, on_time = findings.load_results(key, reported["summary"])
        self.assertEqual(clean.metadata[findings.NAMES].value, "port, railway_station")
        self.assertTrue(on_time.passed)
        self.assertEqual(findings.load_results(key, None), [])
        # A 시도 whose rows a versions build refused is left out as a file is.
        [whole], [clean] = (findings.load_results(key, {"held": held}) for held in ([], [{"sido": "99", "why": "a rule"}]))
        self.assertTrue(whole.passed)
        self.assertEqual((clean.passed, clean.metadata[findings.NAMES].value), (False, "시도 99"))

    def test_a_load_that_only_came_late_warns_and_its_run_succeeds(self):
        # Coordinator 2026-12-26: the first run after a pause loaded everything, passed its contract and ended failed.
        findings, key = self.findings, dagster.AssetKey(["iceberg", "silver", "x"])
        late = {"datagokr__port": {"objects": 2, "since": "2099-01-05T00:00:00Z"},
                "datagokr__airport": {"objects": 1, "since": "2099-01-02T00:00:00.250Z"}}
        summary = {findings.SUMMARY_KEY: {"to_see": {}, "late": late}}

        @dagster.multi_asset(specs=[dagster.AssetSpec(key)], check_specs=findings.load_specs(key, findings.LOAD_COMMANDS[0]))
        def load():
            yield dagster.MaterializeResult(asset_key=key)
            yield from findings.load_results(key, summary)

        result = dagster.materialize([load], instance=self.instance)
        self.assertTrue(result.success)
        self.assertEqual([(each.check_name, each.passed, each.severity.value) for each in result.get_asset_check_evaluations()],
                         [(findings.LOAD_CLEAN, True, "ERROR"), (findings.LOAD_ON_TIME, False, "WARN")])

        def on_time(day):
            began = datetime.datetime(2099, 1, day, tzinfo=datetime.UTC).timestamp()
            return findings.load_results(key, summary, (began, "paused"))[1]

        self.assertEqual(on_time(4).metadata[findings.NAMES].value, "datagokr__airport", "late before the pause began")
        stopped = on_time(1)
        self.assertTrue(stopped.passed, "what became late under the pause is the pause's")
        self.assertEqual((stopped.metadata["late"].value, stopped.metadata["the pause's"].value), (late, "paused"))

    def test_a_column_left_without_more_values_than_before_is_named_and_chance_is_not(self):
        findings, held = self.findings, {}

        def load(**cells):
            counted = {name: {"written": written, "unread": unread} for name, (written, unread) in cells.items()}
            table, check, passed, severity, metadata = findings.values_read(
                "silver.x", {"silver.x": {"unread_values": counted}, "silver.untouched": {}}, lambda _wanted: held)
            self.assertEqual((check, severity), (findings.VALUES_READ, "WARN"))
            held[(table, check)] = (passed, {name: getattr(value, "value", value) for name, value in metadata.items()})
            return metadata.get(findings.NAMES)

        self.assertIsNone(load(area=(1000, 10), day=(1000, 0)), "a first load is a person's to look at")
        self.assertIsNone(load(area=(1000, 14)), "the scatter of the share before")
        self.assertIsNone(load(area=(3, 1), day=(9000, 0)), "one more of a kind already seen")
        self.assertEqual(load(area=(1000, 40), day=(1000, 1)), "silver.x.area, silver.x.day", "a first one is news")
        self.assertEqual(held[("silver.x", findings.VALUES_READ)][1][findings.SO_FAR],
                         {"silver.x.area": [3003, 65], "silver.x.day": [11000, 1]})
        self.assertIsNone(load(area=(100_000, 0)), "read right again")
        self.assertEqual(load(area=(100_000, 9)), "silver.x.area", "held to the better reading")

    def test_every_load_in_passes_reports_load_clean(self):
        # run_passes is what reports it, so the commands named are the modules that call it: the one that loads dataset
        # folders for each of its lanes, another for its one.
        from foundation_dagster import code_versions
        platform = pathlib.Path(__file__).resolve().parents[2]
        folders = platform / code_versions.OBJECT_LANES
        callers = [path for path in folders.parent.glob("*.rs") if "run_passes(&lane" in path.read_text(encoding="utf-8")]
        self.assertIn(folders, callers)
        of_folders = set(code_versions._object_folders(platform))
        self.assertLessEqual(of_folders, set(self.findings.LOAD_COMMANDS))
        self.assertEqual(len(callers) - 1 + len(of_folders), len(self.findings.LOAD_COMMANDS), callers)

    def test_a_verified_sido_whose_served_sample_differs_from_its_gold_warns(self):
        # The launch check (thread 6, 2026-12-19): a 시도's Gold sample held to the packs and the live hostname.
        findings, key = self.findings, self.key
        verified = {"prefix": "99", "gold_snapshot": "900", "compared": 200, "equal": 200, "live_asked": 200,
                    "live_answered": 200, "live_drifted": 0, "live_failed": 0, "differing": [], "held": True}
        [result] = findings.results(key, {findings.SUMMARY_KEY: {"served_vs_gold": verified}})
        self.assertEqual((result.check_name, result.passed, result.severity.value),
                         (findings.SERVED_MATCHES_GOLD, True, "WARN"))
        self.assertEqual((result.metadata["compared"].value, result.metadata["differing"].value), (200, "none"))
        [refused] = findings.results(key, {findings.SUMMARY_KEY: {"served_vs_gold": {
            **verified, "live_drifted": 1, "differing": ["9999900000100000000"], "held": False}}})
        self.assertFalse(refused.passed)
        self.assertEqual(refused.metadata["differing"].value, "9999900000100000000")
        for command in findings.VERIFYING_COMMANDS:
            self.assertEqual([spec.name for spec in findings.specs(key, command)], [findings.SERVED_MATCHES_GOLD])

    def test_a_versions_build_whose_inputs_lost_its_base_pins_warns(self):
        findings, key, reported = self.findings, dagster.AssetKey(["iceberg", "gold", "x"]), self.reported
        self.assertEqual([spec.name for spec in findings.specs(key, findings.VERSIONS_COMMAND)], [findings.BASE_PINS_HELD])
        self.assertEqual(findings.specs(key, "run-x-collect"), [])

        @dagster.multi_asset(specs=[dagster.AssetSpec(key)], check_specs=findings.specs(key, findings.VERSIONS_COMMAND))
        def versions():
            yield dagster.MaterializeResult(asset_key=key)
            yield from findings.results(key, reported.get("summary"))

        self.assertEqual(self.judged({"lost_base_pins": {}}, versions), (True, "WARN"))
        self.assertEqual(self.judged({"lost_base_pins": {"silver.x": 796}}, versions), (False, "WARN"))
        [result] = findings.results(key, {findings.SUMMARY_KEY: {"lost_base_pins": {"silver.x": 796}}})
        self.assertEqual(result.metadata["lost base pins"].value, "silver.x@796")


if __name__ == "__main__":
    unittest.main()
