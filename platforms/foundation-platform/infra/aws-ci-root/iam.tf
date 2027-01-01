# The IAM pipeline role (contract ci.iam): the release's ci job assumes it in GitHub environment
# aws-ci-iam, which only main may enter, with no reviewer (the merge queue is the approval), and applies
# infra/aws-ci with it. It writes the CI roles' policies under ci.path, each role only while it carries the ceiling,
# and that stack's state, and tells the alarm topic when its job fails; nothing else (the ceiling lets no other role
# write them: OnlyTheIamPipelineChangesTheCi). It is this layer's, so nothing it applies reaches it: whatever a merged change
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
  description          = "Assumed by main's environment ${local.ci.iam.environment} of ${local.repository.full_name}: applies the CI roles' policies (infra/aws-ci) under the ceiling."
  assume_role_policy   = data.aws_iam_policy_document.iam_trust.json
  max_session_duration = local.ci.iam.session_minutes * 60
  permissions_boundary = aws_iam_policy.ceiling.arn
}

data "aws_iam_policy_document" "iam" {
  # What a plan of infra/aws-ci or of this stack refreshes is the plan role's read set (reads.tf), attached to this
  # role too; beyond it, IAM's validation of the documents a plan renders (scripts/deploy/aws-stack.py).
  statement {
    sid       = "ValidateThePlansDocuments"
    actions   = ["access-analyzer:ValidatePolicy"]
    resources = ["*"]
  }
  statement {
    sid       = "WriteTheCiStacksState"
    actions   = ["s3:DeleteObject", "s3:PutObject"]
    resources = ["${local.state_bucket}/${dirname(local.ci.state_key)}/*"]
  }
  # A CI role's policies change only while it carries the ceiling (AWS's CreateOrChangeOnlyWithBoundary). The roles
  # themselves, their trust and their boundary are this layer's (roles.tf): it makes, deletes or retags none.
  statement {
    sid       = "ChangeTheCiRolesPoliciesUnderTheCeiling"
    actions   = ["iam:AttachRolePolicy", "iam:DeleteRolePolicy", "iam:DetachRolePolicy", "iam:PutRolePolicy"]
    resources = [local.ci_roles]
    condition {
      test     = "StringEquals"
      variable = "iam:PermissionsBoundary"
      values   = [aws_iam_policy.ceiling.arn]
    }
  }
  statement {
    sid       = "KeepTheCiPolicies"
    actions   = ["iam:CreatePolicy", "iam:CreatePolicyVersion", "iam:DeletePolicy", "iam:DeletePolicyVersion", "iam:SetDefaultPolicyVersion", "iam:TagPolicy", "iam:UntagPolicy"]
    resources = [local.ci_policies]
  }
  # A failed job of a release tells the platform's alarm topic (scripts/deploy/aws-stack.py notify), as every job there does.
  statement {
    sid       = "TellTheAlarmTopic"
    actions   = ["sns:Publish"]
    resources = ["arn:aws:sns:${local.region}:${local.account}:${local.contract.alarms.topic}"]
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
  # This layer's IAM, again in the role's own policy (the ceiling's NeverTheRoot says it too): read, never changed.
  statement {
    sid         = "NeverTheRoot"
    effect      = "Deny"
    not_actions = ["iam:Get*", "iam:List*"]
    resources   = [local.root_roles, local.root_policies, local.workload_boundary, local.oidc_provider]
  }
  # The guards this layer attaches to the CI roles (ai-node.tf ai_node_guard) stay on them.
  statement {
    sid       = "NeverDetachTheFixedLayersPolicies"
    effect    = "Deny"
    actions   = ["iam:DetachRolePolicy"]
    resources = ["*"]
    condition {
      test     = "ArnLike"
      variable = "iam:PolicyARN"
      values   = [local.root_policies]
    }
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
  description = "What the IAM pipeline role may do: the CI roles' policies under the ceiling, and their state (root ADR-0640)."
  policy      = data.aws_iam_policy_document.iam.json
}

resource "aws_iam_role_policy_attachment" "iam" {
  role       = aws_iam_role.iam.name
  policy_arn = aws_iam_policy.iam.arn
}
