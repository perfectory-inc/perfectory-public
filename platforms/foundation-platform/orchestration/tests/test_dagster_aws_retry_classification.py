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
from unittest import mock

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

    def failure(self, make, *args, **kwargs):
        """The Failure `make` returns and the run tags it set (a stand-in for the step's context)."""
        context = mock.Mock()
        context.run.run_id = "run-1"
        failure = make(context, *args, **kwargs)
        tags = {}
        for call in context.instance.add_run_tags.call_args_list:
            self.assertEqual(call.args[0], "run-1")
            tags.update(call.args[1])
        return failure, tags

    def test_a_step_failure_carries_the_classification(self):
        # SSOT item 23: what is not retried in its run is not retried as a run either (dagster.yaml run_retries
        # retry_on_asset_or_op_failure; Dagster's run retry reads only its run tag, never the step's allow_retries).
        failed = self.collect_lane.RunFailed("boom", self.report(1))
        oom = self.collect_lane.RunFailed("killed", self.report(-9))
        cases = [
            ((self.collect_lane.step_failure, "lane", "export", failed), {"load": False}, True),
            ((self.collect_lane.step_failure, "lane", "commit", failed), {"load": True}, False),
            ((self.collect_lane.step_failure, "lane", "export", oom), {"load": False}, False),
            ((self.collect_lane.deterministic_failure, "reported another edition"), {}, False),
        ]
        for (make, *args), kwargs, passing in cases:
            with self.subTest(args=args, kwargs=kwargs):
                failure, tags = self.failure(make, *args, **kwargs)
                self.assertEqual(failure.allow_retries, passing)
                self.assertEqual(tags, {} if passing else self.collect_lane.NO_RUN_RETRY)

    def test_the_run_tag_is_the_one_dagster_reads(self):
        from dagster._core.storage.tags import RETRY_ON_ASSET_OR_OP_FAILURE_TAG

        self.assertEqual(self.collect_lane.NO_RUN_RETRY, {RETRY_ON_ASSET_OR_OP_FAILURE_TAG: "false"})


if __name__ == "__main__":
    unittest.main()
