"""A serving run that left the service behind its Gold is judged by one check every lane carries
(orchestration/dagster/aws/findings.py, W134, coordinator 2026-12-10).

In process with Dagster 1.13 (skipped where Dagster is not installed): an asset carrying the check reports, run after
run, the `findings` its command would put in its outcome's summary; what the check judged is read back.
- a run that reports no Gold head judges it not;
- served_current warns when a serving run ended with the served packs reflecting another snapshot than the Gold head it
  read, none included (a lane not cut over).
Snapshots here are made up.
"""

import importlib.util
import pathlib
import sys
import unittest

AWS = pathlib.Path(__file__).resolve().parents[1] / "dagster" / "aws"

try:
    import dagster
except ImportError:  # pragma: no cover - the default runner has no Dagster
    dagster = None


@unittest.skipIf(dagster is None, "Dagster is not installed here")
class ServedCurrentJudgesWhatAServingRunLeftBehind(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        sys.path.insert(0, str(AWS))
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

    def judged(self, found):
        """(passed, severity) of served_current of one run whose summary reports `found`."""
        self.reported["summary"] = {self.findings.SUMMARY_KEY: found}
        result = dagster.materialize([self.lane], instance=self.instance, raise_on_error=False)
        [verdict] = [event.asset_check_evaluation_data for event in result.all_events
                     if event.event_type_value == "ASSET_CHECK_EVALUATION"]
        return verdict.passed, verdict.severity.value

    def test_a_run_that_reports_no_gold_head_judges_it_not(self):
        self.assertEqual(self.findings.results(self.key, None), [])
        self.assertEqual(self.findings.results(self.key, {"rows": 3}), [])
        self.assertEqual(self.findings.results(self.key, {self.findings.SUMMARY_KEY: {}}), [], "a run that serves nothing")

    def test_a_serving_run_that_left_the_served_packs_behind_its_gold_head_warns(self):
        self.assertEqual(self.judged({"gold_snapshot": "900", "served_snapshot": "900"}), (True, "WARN"))
        self.assertEqual(self.judged({"gold_snapshot": "901", "served_snapshot": "900"}), (False, "WARN"))
        self.assertEqual(self.judged({"gold_snapshot": "901"}), (False, "WARN"), "not cut over: none served")


if __name__ == "__main__":
    unittest.main()
