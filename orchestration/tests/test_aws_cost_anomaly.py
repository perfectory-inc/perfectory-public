"""Cost Anomaly Detection watches the account's spend per service (W141, owner 2026-12-12): free, a daily mail to the
budget's address when a service's anomaly reaches the contract's impact (budget.anomaly). The apply role keeps the
monitor and the subscription, and Cost Explorer's calls carry no Region condition (it is global).

Read from the stacks as their parsers read them (aws_stack.py).
"""

import pathlib
import unittest

import aws_stack
from aws_stack import body

APPLY = pathlib.Path(__file__).resolve().parents[2] / "infra" / "aws-ci" / "apply.tf"


class SpendAnomaliesAreMailed(unittest.TestCase):
    def test_the_monitor_watches_every_service(self):
        monitor = body("aws_ce_anomaly_monitor.services")
        self.assertEqual((monitor["monitor_type"], monitor["monitor_dimension"]), ("DIMENSIONAL", "SERVICE"))

    def test_the_subscription_mails_the_budgets_address_daily_above_the_contracts_impact(self):
        subscription = body("aws_ce_anomaly_subscription.daily")
        self.assertEqual(subscription["frequency"], "DAILY", "an email subscriber takes DAILY or WEEKLY")
        self.assertEqual(subscription["monitor_arn_list"], ["${aws_ce_anomaly_monitor.services.arn}"])
        text = repr(subscription)
        self.assertIn("var.budget_alert_emails", text)
        self.assertIn("ANOMALY_TOTAL_IMPACT_ABSOLUTE", text)
        self.assertIn("local.contract.budget.anomaly.impact_usd", text)
        self.assertGreater(float(aws_stack.contract()["budget"]["anomaly"]["impact_usd"]), 0)

    def test_an_anomaly_reaches_the_alarm_topic_and_so_slack_as_soon_as_it_is_found(self):
        subscription = body("aws_ce_anomaly_subscription.immediate")
        self.assertEqual(subscription["frequency"], "IMMEDIATE", "IMMEDIATE needs an SNS subscriber")
        self.assertEqual(subscription["monitor_arn_list"], ["${aws_ce_anomaly_monitor.services.arn}"])
        self.assertEqual(subscription["subscriber"], [{"type": "SNS", "address": "${aws_sns_topic.alarms.arn}"}])
        self.assertIn("local.contract.budget.anomaly.impact_usd", repr(subscription))
        self.assertIn("costalerts.amazonaws.com", aws_stack.contract()["alarms"]["service_publishers"])

    def test_the_apply_role_keeps_the_monitor_and_the_subscription(self):
        apply = APPLY.read_text(encoding="utf-8")
        self.assertIn('sid = "KeepTheCostAnomalyMonitor"', apply)
        self.assertIn(":anomalymonitor/*", apply)
        self.assertIn(":anomalysubscription/*", apply)


if __name__ == "__main__":
    unittest.main()
