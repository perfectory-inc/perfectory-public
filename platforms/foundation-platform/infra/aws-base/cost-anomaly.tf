# Cost Anomaly Detection (W141, owner 2026-12-12 "무료기능 붙여"): AWS's model of this account's daily spend per service
# notices a service that costs more than its own pattern, before the monthly budget (main.tf) sees the month's total, and
# mails the account's own registered address, as the budget does (var.budget_alert_emails, never committed). Free
# (https://aws.amazon.com/aws-cost-management/aws-cost-anomaly-detection/pricing/). The impact that is worth a mail is
# the contract's (budget.anomaly). Mail is one daily digest: an email subscriber takes DAILY or WEEKLY, and IMMEDIATE needs an
# SNS topic (https://docs.aws.amazon.com/cost-management/latest/userguide/manage-ad.html). So the alarm topic, which
# reaches Slack (chatbot.tf), hears each anomaly as it is found; it lets costalerts.amazonaws.com publish
# (alarms.service_publishers, https://docs.aws.amazon.com/cost-management/latest/userguide/ad-SNS.html).
resource "aws_ce_anomaly_monitor" "services" {
  name              = "${local.project}-services"
  monitor_type      = "DIMENSIONAL"
  monitor_dimension = "SERVICE"
}

resource "aws_ce_anomaly_subscription" "daily" {
  name             = "${local.project}-anomalies"
  frequency        = "DAILY"
  monitor_arn_list = [aws_ce_anomaly_monitor.services.arn]

  dynamic "subscriber" {
    for_each = toset(var.budget_alert_emails)
    content {
      type    = "EMAIL"
      address = subscriber.value
    }
  }

  threshold_expression {
    dimension {
      key           = "ANOMALY_TOTAL_IMPACT_ABSOLUTE"
      match_options = ["GREATER_THAN_OR_EQUAL"]
      values        = [local.contract.budget.anomaly.impact_usd]
    }
  }
}

resource "aws_ce_anomaly_subscription" "immediate" {
  name             = "${local.project}-anomalies-now"
  frequency        = "IMMEDIATE"
  monitor_arn_list = [aws_ce_anomaly_monitor.services.arn]

  subscriber {
    type    = "SNS"
    address = aws_sns_topic.alarms.arn
  }

  threshold_expression {
    dimension {
      key           = "ANOMALY_TOTAL_IMPACT_ABSOLUTE"
      match_options = ["GREATER_THAN_OR_EQUAL"]
      values        = [local.contract.budget.anomaly.impact_usd]
    }
  }

  # Cost Anomaly Detection checks it may publish when it saves the subscription.
  depends_on = [aws_sns_topic_policy.alarms]
}
