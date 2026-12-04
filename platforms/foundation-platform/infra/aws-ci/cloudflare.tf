# The Cloudflare deploys' role and the CI-health alarm's role (W123's move off the data host, coordinator 2026-12-02;
# contract ci.cloudflare, ci.alarm). Each is assumed only by the workflows of its own GitHub environment on main, through
# GitHub's OIDC provider (main.tf), with no stored key.
#
# perfectory-ci-cloudflare does what the front door's IAM user perfectory-cdn-apply did (infra/cdn/apply-policy.json,
# read here so the two never differ; that user's key goes once the first CI apply is green), uses the KMS key the edge
# stacks' OpenTofu state is encrypted with, invokes the credential vendor through its by-PNU smoke alias (the vendor's
# grant is the alias's, root ADR-0623 §2-2) and tells the alarm topic when an apply fails. perfectory-ci-alarm only
# tells the alarm topic.

locals {
  cloudflare  = local.ci.cloudflare
  alarm       = local.ci.alarm
  alarm_topic = "arn:aws:sns:${local.region}:${local.account}:${local.contract.alarms.topic}"
  vend_alias  = "arn:aws:lambda:${local.region}:${local.account}:function:${local.contract.tags.project}-r2-vend:${local.cloudflare.vend_alias}"
}

data "aws_iam_policy_document" "environment_trust" {
  for_each = toset([local.cloudflare.environment, local.alarm.environment])
  statement {
    actions = ["sts:AssumeRoleWithWebIdentity"]
    principals {
      type        = "Federated"
      identifiers = [aws_iam_openid_connect_provider.github.arn]
    }
    condition {
      test     = "StringEquals"
      variable = "${local.ci.oidc.issuer}:aud"
      values   = [local.ci.oidc.audience]
    }
    condition {
      test     = "StringEquals"
      variable = "${local.ci.oidc.issuer}:sub"
      values   = ["${local.subject}:environment:${each.key}"]
    }
  }
}

# The edge stacks' state key: its policy hands the key to the account's IAM (AWS's default key policy statement), so
# the roles below and the SSO admin use it by their own policies; yearly rotation, AWS's default for a customer key.
# The front door's IAM user that re-keyed the states (W123 P4a) has no statement since the apply moved to CI (root
# ADR-0637).
data "aws_iam_policy_document" "edge_state_key" {
  statement {
    sid       = "TheAccountsIamUsesTheKey"
    actions   = ["kms:*"]
    resources = ["*"]
    principals {
      type        = "AWS"
      identifiers = ["arn:aws:iam::${local.account}:root"]
    }
  }
}

resource "aws_kms_key" "edge_state" {
  description             = "OpenTofu state of the edge stacks (shape-ledger, cdn, lakehouse-bucket), aws_kms key provider; used by ${local.cloudflare.role}."
  enable_key_rotation     = true
  deletion_window_in_days = local.cloudflare.state_key_deletion_days
  policy                  = data.aws_iam_policy_document.edge_state_key.json
}

resource "aws_kms_alias" "edge_state" {
  name          = local.cloudflare.state_key_alias
  target_key_id = aws_kms_key.edge_state.key_id
}

resource "aws_iam_role" "cloudflare" {
  name                 = local.cloudflare.role
  path                 = local.ci.path
  description          = "Assumed by main's environment ${local.cloudflare.environment} of ${local.repository.full_name}: applies the edge stacks and the front door (W123)."
  assume_role_policy   = data.aws_iam_policy_document.environment_trust[local.cloudflare.environment].json
  max_session_duration = local.cloudflare.session_minutes * 60
}

# The front door's apply policy, as the IAM user had it.
resource "aws_iam_role_policy" "cloudflare_front_door" {
  name   = "front-door"
  role   = aws_iam_role.cloudflare.id
  policy = file("${path.module}/../../${local.cloudflare.apply_policy}")
}

data "aws_iam_policy_document" "cloudflare" {
  statement {
    sid       = "EncryptTheEdgeStacksState"
    actions   = ["kms:Encrypt", "kms:Decrypt", "kms:GenerateDataKey"]
    resources = [aws_kms_key.edge_state.arn]
  }
  statement {
    sid       = "AskTheVendorForTheSmokesReadGrant"
    actions   = ["lambda:InvokeFunction"]
    resources = [local.vend_alias]
  }
  statement {
    sid       = "TellTheAlarmTopic"
    actions   = ["sns:Publish"]
    resources = [local.alarm_topic]
  }
  # infra/identity-edge keeps the identity tunnel's token in this one secret (W130, contract identity.tunnel_secret):
  # it makes the secret and puts its value, write-only; it never reads a value back (no GetSecretValue).
  statement {
    sid = "KeepTheIdentityTunnelSecret"
    actions = [
      "secretsmanager:CreateSecret",
      "secretsmanager:DeleteSecret",
      "secretsmanager:DescribeSecret",
      "secretsmanager:GetResourcePolicy",
      "secretsmanager:ListSecretVersionIds",
      "secretsmanager:PutSecretValue",
      "secretsmanager:TagResource",
      "secretsmanager:UntagResource",
      "secretsmanager:UpdateSecret",
      "secretsmanager:UpdateSecretVersionStage",
    ]
    resources = ["arn:aws:secretsmanager:${local.region}:${local.account}:secret:${local.contract.identity.tunnel_secret}-*"]
  }
  # The edge stacks' plans validate their policy documents as every plan does (plan.tf ValidateThePlansPolicies).
  statement {
    sid       = "ValidateThePlansPolicies"
    actions   = ["access-analyzer:ValidatePolicy"]
    resources = ["*"]
  }
}

resource "aws_iam_role_policy" "cloudflare" {
  name   = "edge"
  role   = aws_iam_role.cloudflare.id
  policy = data.aws_iam_policy_document.cloudflare.json
}

resource "aws_iam_role" "alarm" {
  name                 = local.alarm.role
  path                 = local.ci.path
  description          = "Assumed by main's environment ${local.alarm.environment} of ${local.repository.full_name}: tells the platform's alarm topic (W123)."
  assume_role_policy   = data.aws_iam_policy_document.environment_trust[local.alarm.environment].json
  max_session_duration = local.alarm.session_minutes * 60
}

data "aws_iam_policy_document" "alarm" {
  statement {
    sid       = "TellTheAlarmTopic"
    actions   = ["sns:Publish"]
    resources = [local.alarm_topic]
  }
}

resource "aws_iam_role_policy" "alarm" {
  name   = "alarm"
  role   = aws_iam_role.alarm.id
  policy = data.aws_iam_policy_document.alarm.json
}

output "cloudflare_role_arn" {
  value = aws_iam_role.cloudflare.arn
}

output "alarm_role_arn" {
  value = aws_iam_role.alarm.arn
}

output "edge_state_key_arn" {
  value = aws_kms_key.edge_state.arn
}
