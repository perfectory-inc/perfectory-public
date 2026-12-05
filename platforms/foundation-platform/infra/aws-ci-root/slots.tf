# The two things of the CI identity that hold data (root ADR-0640 D2): the key the edge stacks' OpenTofu state is
# encrypted with, and the Lakekeeper canary's slot. Each has a resource policy (the key's, the slot's), which no CI role
# writes: they are this layer's, made by infra/aws-ci until root ADR-0640 and adopted here as they are.

# The edge stacks' state key: its policy hands the key to the account's IAM (AWS's default key policy statement), so
# the Cloudflare role (infra/aws-ci cloudflare.tf) and the SSO admin use it by their own policies; yearly rotation, AWS's
# default for a customer key. The front door's IAM user that re-keyed the states (W123 P4a) has no statement since the
# apply moved to CI (root ADR-0637).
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

# The key's id, read with the SSO profile on 2026-12-05 (aws kms describe-key --key-id alias/perfectory-edge-state);
# an import block is inert once the key is in this state.
import {
  to = aws_kms_key.edge_state
  id = "dff38574-a883-4704-9d5e-73ac7db5e0b0"
}

resource "aws_kms_key" "edge_state" {
  description             = "OpenTofu state of the edge stacks (shape-ledger, cdn, lakehouse-bucket), aws_kms key provider; used by ${local.ci.cloudflare.role}."
  enable_key_rotation     = true
  deletion_window_in_days = local.ci.cloudflare.state_key_deletion_days
  policy                  = data.aws_iam_policy_document.edge_state_key.json
}

import {
  to = aws_kms_alias.edge_state
  id = local.ci.cloudflare.state_key_alias
}

resource "aws_kms_alias" "edge_state" {
  name          = local.ci.cloudflare.state_key_alias
  target_key_id = aws_kms_key.edge_state.key_id
}

# The Lakekeeper canary's slot (root ADR-0633): the R2 account token the owner put for the retired dev rig. The canary
# role (infra/aws-ci canary.tf) reads it, and the slot's own policy lets no one else read it.
import {
  to = aws_secretsmanager_secret.canary_r2
  id = local.ci.canary.secret_arn
}

resource "aws_secretsmanager_secret" "canary_r2" {
  name                    = local.ci.canary.secret
  description             = "<account id>:<access key id>:<secret access key>:<token> of the Lakekeeper canary's Cloudflare R2 Admin Read & Write token (the dev rig's, put by the owner). Read only by the canary role (root ADR-0633)."
  recovery_window_in_days = local.ci.canary.secret_recovery_days
}

import {
  to = aws_secretsmanager_secret_policy.canary_r2
  id = local.ci.canary.secret_arn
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
      values   = ["arn:aws:iam::${local.account}:role${local.ci.path}${local.ci.canary.role}"]
    }
  }
}

resource "aws_secretsmanager_secret_policy" "canary_r2" {
  secret_arn          = aws_secretsmanager_secret.canary_r2.arn
  policy              = data.aws_iam_policy_document.canary_r2.json
  block_public_policy = true
}
