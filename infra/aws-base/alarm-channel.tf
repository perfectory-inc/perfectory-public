# The alarm topic and the one way every alarm of the account reaches it (contract alarms.route_reason); chatbot.tf carries it
# to Slack.

resource "aws_sns_topic" "alarms" {
  name = local.contract.alarms.topic
}

# Who may publish: the account's own principals (SNS's default owner statement, as the topic had it) and the AWS
# services of contract alarms.service_publishers, only on this account's behalf (aws:SourceAccount).
data "aws_iam_policy_document" "alarms_topic" {
  statement {
    sid = "TheAccountsOwnPrincipals"
    actions = ["SNS:GetTopicAttributes", "SNS:SetTopicAttributes", "SNS:AddPermission", "SNS:RemovePermission",
    "SNS:DeleteTopic", "SNS:Subscribe", "SNS:ListSubscriptionsByTopic", "SNS:Publish"]
    resources = [aws_sns_topic.alarms.arn]
    principals {
      type        = "AWS"
      identifiers = ["*"]
    }
    condition {
      test     = "StringEquals"
      variable = "AWS:SourceOwner"
      values   = [local.contract.account.id]
    }
  }
  statement {
    sid       = "TheAccountsServicesTellIt"
    actions   = ["sns:Publish"]
    resources = [aws_sns_topic.alarms.arn]
    principals {
      type        = "Service"
      identifiers = local.contract.alarms.service_publishers
    }
    condition {
      test     = "StringEquals"
      variable = "aws:SourceAccount"
      values   = [local.contract.account.id]
    }
  }
}

resource "aws_sns_topic_policy" "alarms" {
  arn    = aws_sns_topic.alarms.arn
  policy = data.aws_iam_policy_document.alarms_topic.json
}

# Every alarm's ALARM, and its OK after an ALARM, take this one way to Slack (contract alarms.route_reason): no alarm has
# an action of its own. CloudWatch sends every state change of every alarm of the account to EventBridge and guarantees
# it; this rule publishes a Chatbot custom notification (names, states and time only: the topic carries metadata only)
# through its own role. It names no alarm and no stack: a new alarm is told from the day it is made. Left out are the
# alarms Application Auto Scaling makes for itself (they scale, nobody acts on them) and, going into ALARM, the
# near-limit alarms, whose contributor rule above names each service.
resource "aws_cloudwatch_event_rule" "alarm_state" {
  name        = "${local.contract.alarms.topic}-state"
  description = "An alarm of the account went into ALARM, or from ALARM to OK."
  event_pattern = jsonencode({
    source        = ["aws.cloudwatch"]
    "detail-type" = ["CloudWatch Alarm State Change"]
    detail = {
      "$or" = [
        { alarmName = [{ "anything-but" = { wildcard = ["TargetTracking-*", "*-near-limit"] } }], state = { value = ["ALARM"] } },
        { alarmName = [{ "anything-but" = { wildcard = "TargetTracking-*" } }], previousState = { value = ["ALARM"] }, state = { value = ["OK"] } },
      ]
    }
  })
}

data "aws_iam_policy_document" "events_assume" {
  statement {
    actions = ["sts:AssumeRole"]
    principals {
      type        = "Service"
      identifiers = ["events.amazonaws.com"]
    }
    condition {
      test     = "StringEquals"
      variable = "aws:SourceAccount"
      values   = [local.contract.account.id]
    }
  }
}

resource "aws_iam_role" "alarm_ok" {
  name                 = "${local.contract.alarms.topic}-ok"
  assume_role_policy   = data.aws_iam_policy_document.events_assume.json
  permissions_boundary = local.workload_boundary
}

data "aws_iam_policy_document" "alarm_ok" {
  statement {
    actions   = ["sns:Publish"]
    resources = [aws_sns_topic.alarms.arn]
  }
}

resource "aws_iam_role_policy" "alarm_ok" {
  name   = "publish"
  role   = aws_iam_role.alarm_ok.id
  policy = data.aws_iam_policy_document.alarm_ok.json
}

resource "aws_cloudwatch_event_target" "alarm_state" {
  rule     = aws_cloudwatch_event_rule.alarm_state.name
  arn      = aws_sns_topic.alarms.arn
  role_arn = aws_iam_role.alarm_ok.arn
  input_transformer {
    input_paths = {
      alarm = "$.detail.alarmName", was = "$.detail.previousState.value", state = "$.detail.state.value"
      time  = "$.detail.state.timestamp"
    }
    # A literal template: jsonencode escapes the angle brackets of a placeholder (as backslash u003c), and EventBridge would
    # not substitute it. It does not escape the values, so an alarm's reason or description, which may hold a quote,
    # stays out.
    input_template = <<-EOT
      {"version": "1.0", "source": "custom", "content": {"textType": "client-markdown", "title": "<state>: <alarm>", "description": "The alarm <alarm> went from <was> to <state> at <time>."}}
    EOT
  }
}

# CloudFront's metrics, so their alarms, are in us-east-1 alone (infra/cdn's front alarm). Their state changes go to this
# Region's bus, where the rule above tells them like any other alarm's.
resource "aws_cloudwatch_event_rule" "alarm_state_global" {
  region      = "us-east-1"
  name        = "${local.contract.alarms.topic}-state"
  description = "Every alarm's state change in this Region goes to the bus of ${local.contract.region}, which tells it."
  event_pattern = jsonencode({
    source        = ["aws.cloudwatch"]
    "detail-type" = ["CloudWatch Alarm State Change"]
  })
}

data "aws_iam_policy_document" "alarm_relay" {
  statement {
    actions   = ["events:PutEvents"]
    resources = ["arn:aws:events:${local.contract.region}:${local.contract.account.id}:event-bus/default"]
  }
}

resource "aws_iam_role" "alarm_relay" {
  name                 = "${local.contract.alarms.topic}-relay"
  assume_role_policy   = data.aws_iam_policy_document.events_assume.json
  permissions_boundary = local.workload_boundary
}

resource "aws_iam_role_policy" "alarm_relay" {
  name   = "relay"
  role   = aws_iam_role.alarm_relay.id
  policy = data.aws_iam_policy_document.alarm_relay.json
}

resource "aws_cloudwatch_event_target" "alarm_state_global" {
  region   = "us-east-1"
  rule     = aws_cloudwatch_event_rule.alarm_state_global.name
  arn      = "arn:aws:events:${local.contract.region}:${local.contract.account.id}:event-bus/default"
  role_arn = aws_iam_role.alarm_relay.arn
}

output "alarm_topic_arn" {
  value = aws_sns_topic.alarms.arn
}
