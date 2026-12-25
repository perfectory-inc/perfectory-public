"""AWS Health reaches the Slack channel (W141, owner 2026-12-12): one EventBridge rule on the account Region's
aws.health events publishes a Chatbot custom notification to the alarms' topic, through the role that already
publishes the alarms' OK and the failed backups, with metadata only.

Read from the stack as its parsers read it (aws_stack.py).
"""

import json
import unittest

from aws_stack import body


class HealthEventsReachTheAlarmTopic(unittest.TestCase):
    def test_the_rule_matches_aws_health_events_only(self):
        rule = body("aws_cloudwatch_event_rule.health")["event_pattern"]
        for word in ('"aws.health"', '"AWS Health Event"'):
            self.assertIn(word, rule)

    def test_the_target_publishes_a_custom_notification_through_the_alarm_ok_role(self):
        target = body("aws_cloudwatch_event_target.health")
        self.assertEqual(target["arn"], "${aws_sns_topic.alarms.arn}")
        self.assertEqual(target["role_arn"], "${aws_iam_role.alarm_ok.arn}")
        transformer = target["input_transformer"][0] if isinstance(target["input_transformer"], list) else target["input_transformer"]
        paths = transformer["input_paths"]
        self.assertEqual(set(paths), {"service", "code", "category", "region", "start"}, "metadata only on this topic")
        template = transformer["input_template"]
        for name in paths:
            self.assertIn(f"<{name}>", template, "a placeholder EventBridge substitutes, not an escaped one")
            template = template.replace(f"<{name}>", "x")
        notification = json.loads(template)
        self.assertEqual((notification["version"], notification["source"]), ("1.0", "custom"))


if __name__ == "__main__":
    unittest.main()
