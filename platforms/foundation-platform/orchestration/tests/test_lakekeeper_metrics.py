"""The catalog's metrics collector: what it writes is what the alarms read, and the catalog runs without it."""

from __future__ import annotations

import unittest

import aws_stack
import yaml

STACK = aws_stack.STACK.parent / "aws-lakekeeper"


class TheCollector(unittest.TestCase):
    def setUp(self) -> None:
        self.config = yaml.safe_load((STACK / "collector.yaml").read_text(encoding="utf-8"))

    def test_each_alarm_reads_a_metric_the_collector_writes(self) -> None:
        transforms = self.config["processors"]["metricstransform"]["transforms"]
        written = {each["new_name"] for each in transforms}
        self.assertLessEqual({alarm["metric"] for alarm in aws_stack.body("local.request_alarms", STACK).values()}, written)
        # A label left on would make a metric, and a cost, for each of its values.
        for each in transforms:
            self.assertEqual([operation["label_set"] for operation in each["operations"]], [[]])

    def test_the_catalog_does_not_need_it(self) -> None:
        collector = aws_stack.body("local.collector", STACK)
        self.assertIs(collector["essential"], False)
        self.assertLess(collector["memory"], 512)
        self.assertEqual(self.config["exporters"]["awsemf"]["output_destination"], "stdout")


if __name__ == "__main__":
    unittest.main()
