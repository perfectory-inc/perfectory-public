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
# it; this rule publishes a Chatbot custom notification (the alarm's name, its own words, states and time only: the topic
# carries metadata only) through its own role. It names no alarm and no stack: a new alarm is told from the day it is
# made, one made by hand without words too. Left out are the alarms Application Auto Scaling makes for itself (they scale,
# nobody acts on them) and those whose words say that the morning message tells them (../alarm).
resource "aws_cloudwatch_event_rule" "alarm_state" {
  name        = "${local.contract.alarms.topic}-state"
  description = "An alarm of the account went into ALARM, or from ALARM to OK."
  event_pattern = jsonencode({
    source        = ["aws.cloudwatch"]
    "detail-type" = ["CloudWatch Alarm State Change"]
    detail = {
      alarmName     = [{ "anything-but" = { wildcard = "TargetTracking-*" } }]
      configuration = { description = [{ "anything-but" = { prefix = jsondecode(file("${path.module}/../../config/promises.contract.json")).told.mark } }, { exists = false }] }
      "$or" = [
        { state = { value = ["ALARM"] } },
        { previousState = { value = ["ALARM"] }, state = { value = ["OK"] } },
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
      alarm = "$.detail.alarmName", words = "$.detail.configuration.description", was = "$.detail.previousState.value"
      state = "$.detail.state.value", time = "$.detail.state.timestamp"
    }
    # A literal template: jsonencode would escape a placeholder's angle brackets.
    input_template = <<-EOT
      {"version": "1.0", "source": "custom", "content": {"textType": "client-markdown", "title": "<state>: <alarm>", "description": "<words>\n(<was> → <state>, <time>)"}}
    EOT
  }
}

# A service that cannot start its server, whichever it is: ECS says so itself, of every service of every cluster, so no
# list of services is kept (Amazon ECS developer guide, service action events). One stopped on purpose asks for no server
# and sends none of these.
resource "aws_cloudwatch_event_rule" "service_cannot_start" {
  name        = "${local.contract.alarms.topic}-service-cannot-start"
  description = "ECS could not start a service's server, again and again."
  event_pattern = jsonencode({
    source        = ["aws.ecs"]
    "detail-type" = ["ECS Service Action"]
    detail        = { eventName = ["SERVICE_TASK_START_IMPAIRED", "SERVICE_TASK_PLACEMENT_FAILURE", "SERVICE_TASK_CONFIGURATION_FAILURE"] }
  })
}

resource "aws_cloudwatch_event_target" "service_cannot_start" {
  rule     = aws_cloudwatch_event_rule.service_cannot_start.name
  arn      = aws_sns_topic.alarms.arn
  role_arn = aws_iam_role.alarm_ok.arn
  input_transformer {
    input_paths    = { service = "$.resources[0]", event = "$.detail.eventName", time = "$.time" }
    input_template = <<-EOT
      {"version": "1.0", "source": "custom", "content": {"textType": "client-markdown", "title": "서비스가 안 뜸", "description": "<service> 의 서버가 되풀이해 못 뜸(<event>, <time>). 볼 곳: ECS 의 그 서비스 사건과 멈춘 작업의 까닭. 할 일: 배포 뒤에 시작됐으면 앞 릴리스로 되돌림."}}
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
