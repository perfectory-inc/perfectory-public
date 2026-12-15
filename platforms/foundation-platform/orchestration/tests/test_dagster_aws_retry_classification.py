"""Which failed lane steps Dagster's RetryPolicy runs again (collect_lane.retried_in_run, step_failure; W145).

Coordinator 2026-12-15 (roadmap §12): one policy retried every failure, a deterministic one too (2026-12-10..11: a
failed bake run five times, about 51 minutes each). A failure is classified in one place, collect_lane, and every
Failure an AWS step raises says whether a retry can help.
"""
from __future__ import annotations

import ast
import pathlib
import sys
import unittest

try:
    import dagster
except ImportError:  # pragma: no cover - the CI image has it
    dagster = None

PLATFORM = pathlib.Path(__file__).resolve().parents[2]
AWS = PLATFORM / "orchestration" / "dagster" / "aws"
sys.path.insert(0, str(PLATFORM / "orchestration" / "tests"))
sys.path.insert(0, str(AWS))


class EveryFailureSaysWhetherARetryHelps(unittest.TestCase):
    def test_no_step_raises_a_failure_without_its_retry_class(self):
        # A bare Failure is retried by default, the incident of 2026-12-10..11; collect_lane's two helpers classify.
        bare = []
        for path in sorted(AWS.glob("*.py")):
            for node in ast.walk(ast.parse(path.read_text(encoding="utf-8"))):
                if (isinstance(node, ast.Call) and getattr(node.func, "id", getattr(node.func, "attr", None)) == "Failure"
                        and not any(keyword.arg == "allow_retries" for keyword in node.keywords)):
                    bare.append(f"{path.name}:{node.lineno}")
        self.assertEqual(bare, [], "raise collect_lane.step_failure or deterministic_failure, or say allow_retries")


@unittest.skipIf(dagster is None, "Dagster is not installed here")
class TheOneClassification(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        from test_dagster_aws_collectors import load

        _, cls.collect_lane = load(hosted=set())

    def report(self, code):
        return self.collect_lane.Report(failed=f"exit {code}", code=code)

    def test_an_oom_kill_is_not_retried_at_the_same_size(self):
        for code in (-9, 137):
            self.assertFalse(self.collect_lane.retried_in_run(False, self.report(code)), code)
        # A lost worker's SIGTERM and a step that never ran are the platform's: retried.
        self.assertTrue(self.collect_lane.retried_in_run(True, self.report(-15)))
        self.assertTrue(self.collect_lane.retried_in_run(True, None))
        self.assertFalse(self.collect_lane.retried_in_run(False, self.report(self.collect_lane.REFUSED_EXIT)))

    def test_a_step_failure_carries_the_classification(self):
        failed = self.collect_lane.RunFailed("boom", self.report(1))
        self.assertTrue(self.collect_lane.step_failure("lane", "export", failed, load=False).allow_retries)
        self.assertFalse(self.collect_lane.step_failure("lane", "commit", failed, load=True).allow_retries)
        oom = self.collect_lane.RunFailed("killed", self.report(-9))
        self.assertFalse(self.collect_lane.step_failure("lane", "export", oom, load=False).allow_retries)
        self.assertFalse(self.collect_lane.deterministic_failure("reported another edition").allow_retries)


if __name__ == "__main__":
    unittest.main()
