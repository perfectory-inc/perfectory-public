# The two roles a workflow of this repository assumes with GitHub's token (root ADR-0627 §2). Each trusts one
# subject only: the plan role a pull request's run, the apply role a job in main's environment, which GitHub
# gives only to runs on main (its deployment branch policy, tools/github/environments.json). The plan workflow
# asks for no token on a fork's pull request, and a fork's run waits for a maintainer's approval before it
# starts at all (tools/github/fork-pr-approval.json).

data "aws_iam_policy_document" "plan_trust" {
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
      values   = ["${local.subject}:${local.ci.plan.event}"]
    }
  }
}

data "aws_iam_policy_document" "apply_trust" {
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
      values   = ["${local.subject}:environment:${local.ci.environment}"]
    }
  }
}

resource "aws_iam_role" "plan" {
  name                 = local.ci.plan.role
  path                 = local.ci.path
  description          = "Assumed by a pull request's workflow of ${local.repository.full_name}: reads what the AWS stacks manage, to plan them (root ADR-0627)."
  assume_role_policy   = data.aws_iam_policy_document.plan_trust.json
  max_session_duration = local.ci.plan.session_minutes * 60
}

resource "aws_iam_role" "apply" {
  name                 = local.ci.apply.role
  path                 = local.ci.path
  description          = "Assumed by main's environment ${local.ci.environment} of ${local.repository.full_name}: applies the stacks CI applies (root ADR-0627)."
  assume_role_policy   = data.aws_iam_policy_document.apply_trust.json
  max_session_duration = local.ci.apply.session_minutes * 60
}

resource "aws_iam_role_policy" "plan" {
  name   = "plan"
  role   = aws_iam_role.plan.id
  policy = data.aws_iam_policy_document.plan.json
}

resource "aws_iam_role_policy" "apply" {
  name   = "apply"
  role   = aws_iam_role.apply.id
  policy = data.aws_iam_policy_document.apply.json
}
