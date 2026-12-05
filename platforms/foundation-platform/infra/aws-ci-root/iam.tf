# The IAM pipeline role (root ADR-0640; contract ci.iam): aws-apply's ci job assumes it in GitHub environment
# aws-ci-iam, which only main may enter, with no reviewer (the merge queue is the approval), and applies
# infra/aws-ci with it. It writes the CI's roles and policies under ci.path, each role only with the ceiling on it,
# and that stack's state; nothing else. It is this layer's, so nothing it applies reaches it: whatever a merged change
# does to the CI roles, the role that applies the fix is untouched. Its environment is its own, so a token the
# other jobs can mint (the apply jobs run third-party providers and modules for hours) is not one it trusts.

data "aws_iam_policy_document" "iam_trust" {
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
      values   = ["${local.subject}:environment:${local.ci.iam.environment}"]
    }
  }
}

resource "aws_iam_role" "iam" {
  name                 = local.ci.iam.role
  path                 = local.ci.root.path
  description          = "Assumed by main's environment ${local.ci.iam.environment} of ${local.repository.full_name}: applies the CI's roles and policies (infra/aws-ci) under the ceiling (root ADR-0640)."
  assume_role_policy   = data.aws_iam_policy_document.iam_trust.json
  max_session_duration = local.ci.iam.session_minutes * 60
  permissions_boundary = aws_iam_policy.ceiling.arn
}

data "aws_iam_policy_document" "iam" {
  # What a plan of infra/aws-ci refreshes, and of this stack (aws-apply plans it, never applies it): IAM, the key's
  # and the slot's configuration, and IAM's validation of the documents a plan renders (scripts/deploy/aws-stack.py).
  statement {
    sid = "ReadTheCiIdentity"
    actions = [
      "access-analyzer:ValidatePolicy",
      "iam:Get*",
      "iam:List*",
      "kms:DescribeKey",
      "kms:GetKeyPolicy",
      "kms:GetKeyRotationStatus",
      "kms:ListAliases",
      "kms:ListResourceTags",
      "secretsmanager:DescribeSecret",
      "secretsmanager:GetResourcePolicy",
      "secretsmanager:ListSecretVersionIds",
    ]
    resources = ["*"]
  }
  statement {
    sid       = "ReadTheStates"
    actions   = ["s3:ListBucket"]
    resources = [local.state_bucket]
  }
  statement {
    sid       = "ReadTheCiIdentitysStates"
    actions   = ["s3:GetObject"]
    resources = ["${local.state_bucket}/${dirname(local.ci.state_key)}/*", "${local.state_bucket}/${dirname(local.ci.root.state_key)}/*"]
  }
  statement {
    sid       = "WriteTheCiStacksState"
    actions   = ["s3:DeleteObject", "s3:PutObject"]
    resources = ["${local.state_bucket}/${dirname(local.ci.state_key)}/*"]
  }
  # A CI role is made, and its policies change, only with the ceiling on it (AWS's CreateOrChangeOnlyWithBoundary).
  statement {
    sid       = "MakeTheCiRolesOnlyUnderTheCeiling"
    actions   = ["iam:AttachRolePolicy", "iam:CreateRole", "iam:DeleteRolePolicy", "iam:DetachRolePolicy", "iam:PutRolePermissionsBoundary", "iam:PutRolePolicy"]
    resources = [local.ci_roles]
    condition {
      test     = "StringEquals"
      variable = "iam:PermissionsBoundary"
      values   = [aws_iam_policy.ceiling.arn]
    }
  }
  statement {
    sid       = "ChangeTheCiRoles"
    actions   = ["iam:DeleteRole", "iam:TagRole", "iam:UntagRole", "iam:UpdateRole", "iam:UpdateRoleDescription"]
    resources = [local.ci_roles]
  }
  statement {
    sid       = "KeepTheCiPolicies"
    actions   = ["iam:CreatePolicy", "iam:CreatePolicyVersion", "iam:DeletePolicy", "iam:DeletePolicyVersion", "iam:SetDefaultPolicyVersion", "iam:TagPolicy", "iam:UntagPolicy"]
    resources = [local.ci_policies]
  }
  # What a CI role holds is the CI's own policies, all in infra/aws-ci: no AWS managed policy, no stack's.
  statement {
    sid       = "AttachOnlyTheCisOwnPolicies"
    effect    = "Deny"
    actions   = ["iam:AttachRolePolicy"]
    resources = ["*"]
    condition {
      test     = "ArnNotLike"
      variable = "iam:PolicyARN"
      values   = [local.ci_policies]
    }
  }
  # This layer, again in the role's own policy (the ceiling says it too): read, never changed.
  statement {
    sid         = "NeverTheRoot"
    effect      = "Deny"
    not_actions = ["iam:Get*", "iam:List*"]
    resources   = [local.root_roles, local.root_policies, local.workload_boundary, local.oidc_provider]
  }
  statement {
    sid       = "NeverAHandOverATrustOrAnAssume"
    effect    = "Deny"
    actions   = ["iam:PassRole", "iam:UpdateAssumeRolePolicy", "sts:AssumeRole", "sts:AssumeRoleWithWebIdentity"]
    resources = ["*"]
  }
}

resource "aws_iam_policy" "iam" {
  name        = local.ci.iam.role
  path        = local.ci.root.path
  description = "What the IAM pipeline role may do: the CI's roles and policies under the ceiling, and their state (root ADR-0640)."
  policy      = data.aws_iam_policy_document.iam.json
}

resource "aws_iam_role_policy_attachment" "iam" {
  role       = aws_iam_role.iam.name
  policy_arn = aws_iam_policy.iam.arn
}
