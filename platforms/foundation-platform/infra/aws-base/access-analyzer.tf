# IAM Access Analyzer's external-access analyzer of the account (W141, owner 2026-12-12 "무료기능 붙여"): it reads the
# resource policies of the account's supported resources (S3 buckets, IAM role trusts, KMS keys, Secrets Manager
# secrets, SNS topics, SQS queues, Lambda functions, ...) and reports each one that lets a principal outside the
# account in, as a finding, again whenever a policy changes. The external-access analyzer is free; only the unused
# and internal access analyzers are charged (https://aws.amazon.com/iam/access-analyzer/pricing/). It changes no
# policy and blocks nothing.
#
# A new active finding tells the Slack channel, as a Chatbot custom notification through the role that publishes the
# alarms' OK (alarm-channel.tf alarm_ok: sns:Publish on the topic only), as backup.tf's failed jobs and health.tf's events
# do: the resource and its type only; the finding itself is read in the IAM console, Access Analyzer.
resource "aws_accessanalyzer_analyzer" "external_access" {
  analyzer_name = "${local.project}-external-access"
  type          = "ACCOUNT"
}

resource "aws_cloudwatch_event_rule" "external_access" {
  name        = "${local.project}-external-access"
  description = "IAM Access Analyzer found a resource of this account that a principal outside it can reach (W141)."
  event_pattern = jsonencode({
    source        = ["aws.access-analyzer"]
    "detail-type" = ["Access Analyzer Finding"]
    resources     = [aws_accessanalyzer_analyzer.external_access.arn]
    detail        = { status = ["ACTIVE"] }
  })
}

resource "aws_cloudwatch_event_target" "external_access" {
  rule     = aws_cloudwatch_event_rule.external_access.name
  arn      = aws_sns_topic.alarms.arn
  role_arn = aws_iam_role.alarm_ok.arn
  input_transformer {
    input_paths = { kind = "$.detail.resourceType", resource = "$.detail.resource" }
    # A literal template, as the alarms' OK: jsonencode would escape a placeholder's angle brackets.
    input_template = <<-EOT
      {"version": "1.0", "source": "custom", "content": {"textType": "client-markdown", "title": "External access: <kind>", "description": "<resource> can be reached from outside the account. IAM console, Access Analyzer, findings."}}
    EOT
  }
}
