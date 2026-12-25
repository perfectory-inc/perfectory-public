"""The public address's alarms (contract cdn-front-door errors_alarm and cost_alarm, infra/cdn): the deploy role may write
them under their names, and a quiet minute is no error."""

from __future__ import annotations

import fnmatch
import json
import unittest

import aws_stack
from aws_stack import PLATFORM, body


class TheFrontsErrorsAlarm(unittest.TestCase):
    def test_the_apply_policy_writes_alarms_of_that_name_alone(self) -> None:
        path = PLATFORM / aws_stack.contract()["ci"]["cloudflare"]["apply_policy"]
        grants = {each["Sid"]: each for each in json.loads(path.read_text(encoding="utf-8"))["Statement"]}
        names = grants["FrontDoorErrorsAlarm"]["Resource"].rpartition(":")[2]
        for each in ("front_errors", "front_cost"):
            with self.subTest(each):
                alarm = body(f"aws_cloudwatch_metric_alarm.{each}", PLATFORM / "infra" / "cdn")
                self.assertTrue(fnmatch.fnmatchcase(alarm["alarm_name"], names))

    def test_a_minute_nobody_asked_anything_breaks_the_run(self) -> None:
        alarm = body("aws_cloudwatch_metric_alarm.front_errors", PLATFORM / "infra" / "cdn")
        self.assertEqual(alarm["treat_missing_data"], "notBreaching")
        self.assertEqual(alarm["datapoints_to_alarm"], alarm["evaluation_periods"])


if __name__ == "__main__":
    unittest.main()
