"""IAM Access Analyzer's external-access analyzer watches the account (W141, owner 2026-12-12): free, it changes no
policy, and a new active finding reaches the Slack channel through the alarms' topic and the role that publishes the
alarms' OK, with the resource and its type only. The apply role may keep the analyzer by the managed names and let it
make its service-linked role.

Read from the stacks as their parsers read them (aws_stack.py).
"""

import json
import pathlib
import unittest

from aws_stack import body

APPLY = pathlib.Path(__file__).resolve().parents[2] / "infra" / "aws-ci" / "apply.tf"


class TheAccountHasAnExternalAccessAnalyzer(unittest.TestCase):
    def test_the_analyzer_is_the_free_account_kind(self):
        self.assertEqual(body("aws_accessanalyzer_analyzer.external_access")["type"], "ACCOUNT",
                         "the unused and internal access analyzers are charged")

    def test_an_active_finding_of_this_analyzer_publishes_a_custom_notification(self):
        rule = body("aws_cloudwatch_event_rule.external_access")["event_pattern"]
        for word in ('"aws.access-analyzer"', '"Access Analyzer Finding"', "aws_accessanalyzer_analyzer.external_access.arn",
                     '["ACTIVE"]'):
            self.assertIn(word, rule)
        target = body("aws_cloudwatch_event_target.external_access")
        self.assertEqual(target["arn"], "${aws_sns_topic.alarms.arn}")
        self.assertEqual(target["role_arn"], "${aws_iam_role.alarm_ok.arn}")
        transformer = target["input_transformer"][0] if isinstance(target["input_transformer"], list) else target["input_transformer"]
        paths = transformer["input_paths"]
        self.assertEqual(set(paths), {"kind", "resource"}, "the resource and its type only on this topic")
        template = transformer["input_template"]
        for name in paths:
            self.assertIn(f"<{name}>", template, "a placeholder EventBridge substitutes, not an escaped one")
            template = template.replace(f"<{name}>", "x")
        notification = json.loads(template)
        self.assertEqual((notification["version"], notification["source"]), ("1.0", "custom"))

    def test_the_apply_role_keeps_it_by_the_managed_names_and_lets_it_make_its_role(self):
        apply = APPLY.read_text(encoding="utf-8")
        self.assertIn('sid       = "KeepTheAccessAnalyzer"', apply)
        self.assertIn('analyzer/${name}-*"]', apply)
        self.assertIn('"access-analyzer.amazonaws.com"', apply)


if __name__ == "__main__":
    unittest.main()
