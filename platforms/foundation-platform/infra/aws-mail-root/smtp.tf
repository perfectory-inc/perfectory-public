# The identity provider's SMTP credentials (contract identity.smtp, W130c, coordinator 2026-12-10, owner approved): SES's
# SMTP interface takes an IAM user's key, from which the SMTP password is derived (SES developer guide, Obtaining SES
# SMTP credentials; the provider's ses_smtp_password_v4). The ceiling refuses users and keys to every CI role, so only
# the SSO profile applies this stack (scripts/deploy/aws-stack.py apply mail-root, after ci-root, which makes its state
# key). The key and the password are in this stack's state: OpenTofu encrypts it with the mail state key, which only
# the SSO roles may use, since every CI role may read the state bucket's objects. The user may send only as the
# contract's sender from the verified domain; the secret holding the SMTP user and password is read only by the
# identity config task's execution role (infra/aws identity.tf), which hands it to Zitadel (infra/identity-zitadel),
# and by the SSO roles, whose refresh of the secret's version reads it.
locals {
  contract           = jsondecode(file("${path.module}/../../config/aws-platform.contract.json"))
  account            = local.contract.account.id
  region             = local.contract.region
  smtp               = local.contract.identity.smtp
  smtp_config_reader = "arn:aws:iam::${local.account}:role/perfectory-platform-identity-config-execution"
  smtp_sso_roles     = "arn:aws:iam::${local.account}:${local.smtp.sso_roles}"
  smtp_identity      = "arn:aws:ses:${local.region}:${local.account}:identity/${local.smtp.domain}"
}

resource "aws_iam_user" "smtp" {
  name = local.smtp.user_name
}

data "aws_iam_policy_document" "smtp" {
  statement {
    sid       = "SendAsTheSenderOnly"
    actions   = ["ses:SendRawEmail"]
    resources = [local.smtp_identity]
    condition {
      test     = "StringEquals"
      variable = "ses:FromAddress"
      values   = [local.smtp.sender_address]
    }
  }
}

resource "aws_iam_user_policy" "smtp" {
  name   = "send-as-the-sender"
  user   = aws_iam_user.smtp.name
  policy = data.aws_iam_policy_document.smtp.json
}

resource "aws_iam_access_key" "smtp" {
  user = aws_iam_user.smtp.name
}

resource "aws_secretsmanager_secret" "smtp" {
  name        = local.smtp.secret
  description = "SES SMTP credentials of Zitadel's mail (user, password), made by the fixed layer. Read only by the identity config task's execution role."
}

resource "aws_secretsmanager_secret_version" "smtp" {
  secret_id                = aws_secretsmanager_secret.smtp.id
  secret_string_wo         = jsonencode({ user = aws_iam_access_key.smtp.id, password = aws_iam_access_key.smtp.ses_smtp_password_v4 })
  secret_string_wo_version = 1
}

data "aws_iam_policy_document" "smtp_secret" {
  statement {
    sid       = "OnlyTheIdentityConfigReads"
    effect    = "Deny"
    actions   = ["secretsmanager:GetSecretValue"]
    resources = ["*"]
    principals {
      type        = "*"
      identifiers = ["*"]
    }
    condition {
      test     = "ArnNotLike"
      variable = "aws:PrincipalArn"
      values   = [local.smtp_config_reader, local.smtp_sso_roles]
    }
  }
}

resource "aws_secretsmanager_secret_policy" "smtp" {
  secret_arn          = aws_secretsmanager_secret.smtp.arn
  policy              = data.aws_iam_policy_document.smtp_secret.json
  block_public_policy = true
}