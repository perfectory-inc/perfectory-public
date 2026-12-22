#!/usr/bin/env python3
"""After a deploy, a broken service and a probe that did not run are told apart, and a blip is neither."""

from __future__ import annotations

import json
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import edge_probe_after_deploy as probe  # noqa: E402

CONTRACT = {"region": "ap-northeast-2", "tags": {"project": "p"}, "edge_probe": {"timeout_seconds": 300}}
OLD = "p-edge-probe-api-old"


def lambda_answers(done, body=None):
    """The AWS CLI invoking a Lambda: its metadata on stdout, the function's own answer in the file named last."""
    def call(*args):
        if done is not None:
            Path(args[-1]).write_text(json.dumps(body), encoding="utf-8")
        return done
    return call


class OneRead(unittest.TestCase):
    def test_a_probe_that_died_names_no_service(self) -> None:
        # 2026-12-22 08:22Z, after a deploy: every run ended so, and its silence alarm came 46 minutes later.
        died = lambda_answers({"StatusCode": 200, "FunctionError": "Unhandled"},
                              {"errorType": "AttributeError", "errorMessage": "'str' object has no attribute 'read_text'"})
        self.assertIsNone(probe.read(CONTRACT, died))
        self.assertIsNone(probe.read(CONTRACT, lambda_answers(None)), "the call itself failed")
        self.assertIsNone(probe.read(CONTRACT, lambda_answers({"StatusCode": 200}, {"probed": 0, "failed": []})))

    def test_a_probe_that_finished_names_what_fails(self) -> None:
        done = lambda_answers({"StatusCode": 200}, {"probed": 9, "failed": ["api.new"]})
        self.assertEqual(probe.read(CONTRACT, done), ["api.new"])


class TheAlarmsBefore(unittest.TestCase):
    def test_only_one_in_alarm_since_before_the_deploy_is_old(self) -> None:
        alarms = {"MetricAlarms": [{"AlarmName": OLD, "StateTransitionedTimestamp": "2026-12-22T04:38:53.123000+00:00"},
                                   {"AlarmName": "p-edge-probe-tiles", "StateTransitionedTimestamp": "2026-12-22T17:42:00+09:00"}]}
        self.assertEqual(probe.failing_since_before(CONTRACT, "2026-12-22T08:38:00Z", lambda *_: alarms), {OLD})
        self.assertEqual(probe.failing_since_before(CONTRACT, "2026-12-22T08:38:00Z", lambda *_: None), set())


class TheVerdict(unittest.TestCase):
    def judge(self, *reads):
        left, waits = list(reads), []
        found = probe.verdict(CONTRACT, {OLD}, lambda: left.pop(0), waits.append)
        self.assertEqual(left, [], "every read was made")
        return found, len(waits)

    def test_it_reads_again_only_for_something_new(self) -> None:
        self.assertEqual(self.judge([]), (([], []), 0))
        self.assertEqual(self.judge(["api.old"]), (([], ["api.old"]), 0), "failing before the deploy")
        self.assertEqual(self.judge(["tiles", "api.old"], ["api.old"]), (([], ["api.old"]), 1), "a blip")
        self.assertEqual(self.judge(["tiles"], ["api.new"]), (([], []), 1), "each failed once")
        self.assertEqual(self.judge(["tiles", "api.old"], ["tiles", "api.old"]), ((["tiles"], ["api.old"]), 1))
        self.assertEqual(self.judge(None, []), (([], []), 1), "the probe came back")
        self.assertEqual(self.judge(None, None), ((None, []), 1))
        self.assertEqual(self.judge(["tiles"], None), ((None, []), 1))

    def test_the_message_says_which_of_the_two_it_is(self) -> None:
        self.assertIsNone(probe.message("aws-apply", "u", []))
        self.assertIn("감시 못 함", probe.message("aws-apply", "u", None)[0])
        down = probe.message("aws-apply", "u", ["tiles"])[0]
        self.assertIn("서비스 고장", down)
        self.assertIn("tiles", down)


if __name__ == "__main__":
    unittest.main()
