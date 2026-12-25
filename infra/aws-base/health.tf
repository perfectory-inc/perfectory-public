# AWS Health tells the Slack channel (W141, owner 2026-12-12 "무료기능 붙여"): an issue, a scheduled change (an RDS or
# Fargate maintenance, a retiring instance) or an account notification about this account's resources or its Region's
# services, as AWS publishes it on the default event bus of the Region it concerns
# (https://docs.aws.amazon.com/health/latest/ug/cloudwatch-events-health.html). The rule lives in the account's
# Region, where every resource of the stacks is; global events (IAM's) arrive only in us-east-1 and are not covered
# (https://docs.aws.amazon.com/health/latest/ug/choosing-a-region.html, Global events). Free: EventBridge delivers AWS
# service events to the default bus at no charge, and Chatbot is free; the topic is the alarms' (alarm-channel.tf).
#
# Published as a Chatbot custom notification with the role that publishes the alarms' OK (alarm-channel.tf alarm_ok:
# sns:Publish on the topic only), as backup.tf's failed jobs are: metadata only (service, event type, category,
# Region, start), and the event itself is read in the AWS Health Dashboard.
resource "aws_cloudwatch_event_rule" "health" {
  name        = "${local.project}-health"
  description = "An AWS Health event of this account or its Region (W141)."
  event_pattern = jsonencode({
    source        = ["aws.health"]
    "detail-type" = ["AWS Health Event"]
  })
}

resource "aws_cloudwatch_event_target" "health" {
  rule     = aws_cloudwatch_event_rule.health.name
  arn      = aws_sns_topic.alarms.arn
  role_arn = aws_iam_role.alarm_ok.arn
  input_transformer {
    input_paths = {
      service  = "$.detail.service"
      code     = "$.detail.eventTypeCode"
      category = "$.detail.eventTypeCategory"
      region   = "$.region"
      start    = "$.detail.startTime"
    }
    # A literal template, as the alarms' OK: jsonencode would escape a placeholder's angle brackets.
    input_template = <<-EOT
      {"version": "1.0", "source": "custom", "content": {"textType": "client-markdown", "title": "AWS Health: <service> <category>", "description": "<code> in <region> from <start>. AWS Health Dashboard, Your account health."}}
    EOT
  }
}
