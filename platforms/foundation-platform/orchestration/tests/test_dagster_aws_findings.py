"""A serving run that left the service behind its Gold is judged by one check every lane carries
(orchestration/foundation_dagster/findings.py, W134, coordinator 2026-12-10).

In process with Dagster 1.13 (skipped where Dagster is not installed): an asset carrying the check reports, run after
run, the `findings` its command would put in its outcome's summary; what the check judged is read back.
- a run that reports no Gold head judges it not;
- served_current warns when a serving run ended with the served packs reflecting another snapshot than the Gold head it
  read, none included (a lane not cut over);
- heads_warm warns when a bake that published packs left some of their heads unread by the live hostname, and judges
  nothing of a run that published none;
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
class ServedCurrentJudgesWhatAServingRunLeftBehind(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        spec = importlib.util.spec_from_file_location("aws_findings", AWS / "findings.py")
        cls.findings = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(cls.findings)

    def setUp(self):
        self.instance = dagster.DagsterInstance.ephemeral()
        self.addCleanup(self.instance.dispose)
        self.key = dagster.AssetKey(["collect", "x_bake"])
        self.reported = {}
        findings, key, reported = self.findings, self.key, self.reported

        @dagster.multi_asset(specs=[dagster.AssetSpec(key)], check_specs=findings.specs(key, findings.COMMAND))
        def lane():
            yield dagster.MaterializeResult(asset_key=key)
            yield from findings.results(key, reported.get("summary"))

        self.lane = lane

    def judged(self, found, lane=None, check=None):
        """(passed, severity) of the check (the one judged, or `check`) of one run whose summary reports `found`."""
        self.reported["summary"] = {self.findings.SUMMARY_KEY: found}
        result = dagster.materialize([lane or self.lane], instance=self.instance, raise_on_error=False)
        [verdict] = [event.asset_check_evaluation_data for event in result.all_events
                     if event.event_type_value == "ASSET_CHECK_EVALUATION"
                     and check in (None, event.asset_check_evaluation_data.check_name)]
        return verdict.passed, verdict.severity.value

    def test_a_run_that_reports_no_gold_head_judges_it_not(self):
        self.assertEqual(self.findings.results(self.key, None), [])
        self.assertEqual(self.findings.results(self.key, {"rows": 3}), [])
        self.assertEqual(self.findings.results(self.key, {self.findings.SUMMARY_KEY: {}}), [], "a run that serves nothing")

    def test_a_serving_run_that_left_the_served_packs_behind_its_gold_head_warns(self):
        self.assertEqual(self.judged({"gold_snapshot": "900", "served_snapshot": "900"}), (True, "WARN"))
        self.assertEqual(self.judged({"gold_snapshot": "901", "served_snapshot": "900"}), (False, "WARN"))
        self.assertEqual(self.judged({"gold_snapshot": "901"}), (False, "WARN"), "not cut over: none served")

    def test_a_bake_that_left_published_pack_heads_cold_warns(self):
        warm = self.findings.HEADS_WARM
        self.assertEqual(self.judged({"heads_warmed": 19000, "heads_unwarmed": 0}), (True, "WARN"))
        self.assertEqual(self.judged({"gold_snapshot": "900", "served_snapshot": "900", "heads_warmed": 18990,
                                      "heads_unwarmed": 10}, check=warm), (False, "WARN"))
        [result] = self.findings.results(self.key, {self.findings.SUMMARY_KEY: {"heads_warmed": 3, "heads_unwarmed": 1}})
        self.assertEqual((result.metadata["warmed"].value, result.metadata["not warmed"].value), (3, 1))

    def test_a_takeover_s_first_sido_blocks_unless_it_baked_documents_and_withheld_none(self):
        # W129, owner 2026-12-16: the lane bakes one 시도 alone first, and nothing is served yet.
        findings, key = self.findings, self.key
        [spec] = [spec for spec in findings.specs(key, findings.COMMAND) if spec.name == findings.FIRST_SIDO_HELD]
        self.assertTrue(spec.blocking)
        first = {"prefixes": ["99"], "shards": 1, "documents": 120, "withheld": 0, "held": True}
        [result] = findings.results(key, {findings.SUMMARY_KEY: {"first_sido": first}})
        self.assertEqual((result.check_name, result.passed, result.severity.value), (findings.FIRST_SIDO_HELD, True, "ERROR"))
        self.assertEqual((result.metadata["prefixes"].value, result.metadata["documents"].value), ("99", 120))
        [refused] = findings.results(key, {findings.SUMMARY_KEY: {"first_sido": {**first, "withheld": 2, "held": False}}})
        self.assertFalse(refused.passed)
        self.assertEqual(findings.results(key, {findings.SUMMARY_KEY: {"heads_warmed": 0, "heads_unwarmed": 0}})[0].check_name,
                         findings.HEADS_WARM, "a run that is no first 시도 judges it not")

    def test_a_takeover_whose_first_sido_fails_ends_its_run_failed_and_one_that_holds_ends_it_done(self):
        # An approved plan asks a lane once: a run that published nothing must not count as done.
        findings, key, reported = self.findings, self.key, self.reported
        judged = [spec for spec in findings.specs(key, findings.COMMAND) if spec.name == findings.FIRST_SIDO_HELD]

        @dagster.multi_asset(specs=[dagster.AssetSpec(key)], check_specs=judged)
        def takeover():
            yield dagster.MaterializeResult(asset_key=key)
            yield from findings.results(key, reported["summary"])

        first = {"prefixes": ["99"], "shards": 1, "documents": 120, "withheld": 0, "held": True}
        for found, ended in ((first, True), ({**first, "withheld": 2, "held": False}, False),
                             ({**first, "documents": 0, "held": False}, False)):
            reported["summary"] = {findings.SUMMARY_KEY: {"first_sido": found}}
            result = dagster.materialize([takeover], instance=self.instance, raise_on_error=False)
            self.assertIs(result.success, ended, found)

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
        self.assertEqual(self.judged({"heads_warmed": 0, "heads_unwarmed": 0}), (True, "WARN"),
                         "a run that names no 시도 judges it not")
        self.assertEqual([spec.name for spec in self.findings.specs(dagster.AssetKey(["x"]), self.findings.PROFILE_COMMAND)],
                         [self.findings.SERVED_MATCHES_GOLD], "the profile export verifies a 시도 too, and reports no other")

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
