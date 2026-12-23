# The staff organization's break-glass account's credentials (contract identity.break_glass, scale-ledger S29): a
# password and a TOTP secret, generated here, which the config task sets when it makes the user (infra/identity-zitadel
# zitadel_human_user.break_glass, write-only: neither reaches a state). A new generation writes new ones, and the config
# task (its input carries the generation) makes a new user with them.
#
# Using the account means reading this secret, since the Zitadel console is reached only through ECS Exec port
# forwarding: a person reading it (the root user, an IAM user, or an IAM Identity Center role) tells the Slack channel
# at once, through the alarms' topic, as access-analyzer.tf's findings do. The config task's own read at its start is a
# role's, and says nothing. Read-only calls reach EventBridge only with the rule state that asks for every management
# event; the account's trail (infra/aws-ci-root trail.tf) records them.

locals {
  break_glass = local.contract.identity.break_glass
}

resource "aws_secretsmanager_secret" "identity_break_glass" {
  name        = local.identity.secrets.break_glass
  description = "The staff organization's break-glass account (${local.break_glass.username}): its password and TOTP secret. Reading it is an urgent alarm."
}

ephemeral "aws_secretsmanager_random_password" "identity_break_glass_password" {
  password_length = 40
  # Typed by hand in an emergency: no quote, backslash or backtick.
  exclude_characters = "\"'\\`"
}

# Base32 (RFC 4648, A-Z and 2-7), the alphabet of a TOTP secret: 32 characters are 160 bits.
ephemeral "aws_secretsmanager_random_password" "identity_break_glass_totp" {
  password_length     = 32
  exclude_lowercase   = true
  exclude_punctuation = true
  exclude_characters  = "0189"
}

resource "aws_secretsmanager_secret_version" "identity_break_glass" {
  secret_id = aws_secretsmanager_secret.identity_break_glass.id
  secret_string_wo = jsonencode({
    password    = ephemeral.aws_secretsmanager_random_password.identity_break_glass_password.random_password
    totp_secret = ephemeral.aws_secretsmanager_random_password.identity_break_glass_totp.random_password
  })
  secret_string_wo_version = local.break_glass.generation
}

resource "aws_cloudwatch_event_rule" "break_glass_read" {
  name        = "${local.project}-break-glass-read"
  description = "A person read the staff break-glass account's credentials (contract identity.break_glass)."
  state       = "ENABLED_WITH_ALL_CLOUDTRAIL_MANAGEMENT_EVENTS"
  event_pattern = jsonencode({
    source        = ["aws.secretsmanager"]
    "detail-type" = ["AWS API Call via CloudTrail"]
    detail = {
      eventSource = ["secretsmanager.amazonaws.com"]
      eventName   = ["GetSecretValue", "BatchGetSecretValue"]
      # By name or ARN, alone or in a batch's list (an array matches when any element does).
      requestParameters = { "$or" = [
        { secretId = [{ wildcard = "*${local.identity.secrets.break_glass}*" }] },
        { secretIdList = [{ wildcard = "*${local.identity.secrets.break_glass}*" }] },
      ] }
      "$or" = [
        { userIdentity = { type = ["Root", "IAMUser"] } },
        { userIdentity = { sessionContext = { sessionIssuer = { userName = [{ prefix = "AWSReservedSSO_" }] } } } },
      ]
    }
  })
}

resource "aws_cloudwatch_event_target" "break_glass_read" {
  rule     = aws_cloudwatch_event_rule.break_glass_read.name
  arn      = data.aws_sns_topic.alarms.arn
  role_arn = data.aws_iam_role.alarm_ok.arn
  input_transformer {
    input_paths = { who = "$.detail.userIdentity.arn", at = "$.time" }
    # A literal template, as the alarms' OK: jsonencode would escape a placeholder's angle brackets.
    input_template = <<-EOT
      {"version": "1.0", "source": "custom", "content": {"textType": "client-markdown", "title": "URGENT: staff break-glass credentials read", "description": "<who> read the break-glass account's password and TOTP secret at <at>. If this is not a planned recovery, rotate it now: raise identity.break_glass.generation in the contract."}}
    EOT
  }
}
