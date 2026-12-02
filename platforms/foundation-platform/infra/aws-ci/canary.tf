# The Lakekeeper canary's role and its one secret (root ADR-0633). The canary is a GitHub Actions job of main's
# environment (aws-apply.yml lakekeeper-canary): before Lakekeeper prod changes, it runs the pinned catalog, OpenFGA,
# PostgreSQL and a mock issuer on the runner, created and destroyed with the job, and its warehouse lives under a
# prefix of the dev bucket of its own run. Lakekeeper hands out R2 credentials only from an account token (warehouse
# credential, upstream storage-s3 "Cloudflare R2"), so the job needs the one the owner put for the dev rig: this role
# reads that slot and nothing else, and the slot's own policy lets no one else read it. The apply role may not read a
# secret value (apply.tf NoWorkloadData), so it is a role of its own.
#
# The slot was the dev rig's (infra/aws-lakekeeper/warehouse.tf); the rig's retirement takes it out of that stack's
# state before the destroy (contract ci.stacks.lakekeeper-dev.retired.keep) and this stack adopts it as it is, value
# included: the owner places no new token (owner 2026-12-02).

locals {
  canary = local.ci.canary
}

resource "aws_iam_role" "canary" {
  name                 = local.canary.role
  path                 = local.ci.path
  description          = "Assumed by main's environment ${local.ci.environment} of ${local.repository.full_name}: reads the Lakekeeper canary's R2 credential (root ADR-0633)."
  assume_role_policy   = data.aws_iam_policy_document.apply_trust.json
  max_session_duration = local.canary.session_minutes * 60
}

data "aws_iam_policy_document" "canary" {
  statement {
    sid       = "ReadTheCanarysR2Credential"
    actions   = ["secretsmanager:GetSecretValue"]
    resources = [aws_secretsmanager_secret.canary_r2.arn]
  }
}

resource "aws_iam_role_policy" "canary" {
  name   = "canary"
  role   = aws_iam_role.canary.id
  policy = data.aws_iam_policy_document.canary.json
}

import {
  to = aws_secretsmanager_secret.canary_r2
  id = local.canary.secret_arn
}

resource "aws_secretsmanager_secret" "canary_r2" {
  name                    = local.canary.secret
  description             = "<account id>:<access key id>:<secret access key>:<token> of the Lakekeeper canary's Cloudflare R2 Admin Read & Write token (the dev rig's, put by the owner). Read only by the canary role (root ADR-0633)."
  recovery_window_in_days = local.canary.secret_recovery_days
}

import {
  to = aws_secretsmanager_secret_policy.canary_r2
  id = local.canary.secret_arn
}

data "aws_iam_policy_document" "canary_r2" {
  statement {
    sid       = "OnlyTheCanaryReads"
    effect    = "Deny"
    actions   = ["secretsmanager:GetSecretValue"]
    resources = ["*"]
    principals {
      type        = "*"
      identifiers = ["*"]
    }
    condition {
      test     = "ArnNotEquals"
      variable = "aws:PrincipalArn"
      values   = [aws_iam_role.canary.arn]
    }
  }
}

resource "aws_secretsmanager_secret_policy" "canary_r2" {
  secret_arn          = aws_secretsmanager_secret.canary_r2.arn
  policy              = data.aws_iam_policy_document.canary_r2.json
  block_public_policy = true
}

output "canary_role_arn" {
  value = aws_iam_role.canary.arn
}
