# Zitadel's administrator token (contract identity.secrets.tokens) opens every staff and member account, and only tasks read
# it day to day. A person reading it (the root user, an IAM user or an IAM Identity Center role) tells the Slack channel
# at once, through the alarms' topic, as access-analyzer.tf's findings do; a task's or the deployment's own read is
# another role's, and says nothing. Read-only calls reach EventBridge only with the rule state that asks for every
# management event; the account's trail (infra/aws-ci-root trail.tf) records them.
resource "aws_cloudwatch_event_rule" "identity_tokens_read" {
  name        = "${local.project}-identity-tokens-read"
  description = "A person read Zitadel's administrator token (contract identity.secrets.tokens)."
  state       = "ENABLED_WITH_ALL_CLOUDTRAIL_MANAGEMENT_EVENTS"
  event_pattern = jsonencode({
    source        = ["aws.secretsmanager"]
    "detail-type" = ["AWS API Call via CloudTrail"]
    detail = {
      eventSource = ["secretsmanager.amazonaws.com"]
      eventName   = ["GetSecretValue", "BatchGetSecretValue"]
      # By name or ARN, alone or in a batch's list (an array matches when any element does).
      requestParameters = { "$or" = [
        { secretId = [{ wildcard = "*${local.identity.secrets.tokens}*" }] },
        { secretIdList = [{ wildcard = "*${local.identity.secrets.tokens}*" }] },
      ] }
      "$or" = [
        { userIdentity = { type = ["Root", "IAMUser"] } },
        { userIdentity = { sessionContext = { sessionIssuer = { userName = [{ prefix = "AWSReservedSSO_" }] } } } },
      ]
    }
  })
}

resource "aws_cloudwatch_event_target" "identity_tokens_read" {
  rule     = aws_cloudwatch_event_rule.identity_tokens_read.name
  arn      = data.aws_sns_topic.alarms.arn
  role_arn = data.aws_iam_role.alarm_ok.arn
  input_transformer {
    input_paths = { who = "$.detail.userIdentity.arn", at = "$.time" }
    # A literal template, as the alarms' OK: jsonencode would escape a placeholder's angle brackets.
    input_template = <<-EOT
      {"version": "1.0", "source": "custom", "content": {"textType": "client-markdown", "title": "URGENT: a person read Zitadel's administrator token", "description": "<who> read perfectory-platform/identity-tokens at <at>. Expected only while someone lets a staff member back in by hand (platforms/identity-platform/README.md). Otherwise the token is out and opens every account: renew it now, twice (the same README, token_early)."}}
    EOT
  }
}
