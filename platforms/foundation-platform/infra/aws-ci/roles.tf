# The two roles a workflow of this repository assumes with GitHub's token (root ADR-0627 §2): the plan role a pull
# request's run, the apply role a job in main's environment, which GitHub gives only to runs on main (its deployment
# branch policy, tools/github/environments.json). The plan workflow asks for no token on a fork's pull request, and a
# fork's run waits for a maintainer's approval before it starts at all (tools/github/fork-pr-approval.json). The plan
# role also trusts the IAM pipeline's environment, also main's only: after it applies this stack, aws-apply's ci job
# plans every stack as this role, so a merged change that left a pull request unable to plan is found and rolled back
# at once (root ADR-0640 D4). It reads only, so that subject reaches nothing a pull request's does not.

data "aws_iam_policy_document" "plan_trust" {
  statement {
    actions = ["sts:AssumeRoleWithWebIdentity"]
    principals {
      type        = "Federated"
      identifiers = [local.oidc_provider]
    }
    condition {
      test     = "StringEquals"
      variable = "${local.ci.oidc.issuer}:aud"
      values   = [local.ci.oidc.audience]
    }
    condition {
      test     = "StringEquals"
      variable = "${local.ci.oidc.issuer}:sub"
      values   = ["${local.subject}:${local.ci.plan.event}", "${local.subject}:environment:${local.ci.iam.environment}"]
    }
  }
}

data "aws_iam_policy_document" "apply_trust" {
  statement {
    actions = ["sts:AssumeRoleWithWebIdentity"]
    principals {
      type        = "Federated"
      identifiers = [local.oidc_provider]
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
  permissions_boundary = local.ceiling
}

resource "aws_iam_role" "apply" {
  name                 = local.ci.apply.role
  path                 = local.ci.path
  description          = "Assumed by main's environment ${local.ci.environment} of ${local.repository.full_name}: applies the stacks CI applies (root ADR-0627)."
  assume_role_policy   = data.aws_iam_policy_document.apply_trust.json
  max_session_duration = local.ci.apply.session_minutes * 60
  permissions_boundary = local.ceiling
}

# Their permissions are managed policies of this stack, under the CI path, which the apply role may not touch
# (NeverTheCiIdentity), split by concern: IAM holds a role's inline policies to 10,240 characters all told, and the
# apply role's one inline policy outgrew it (10,835 with W128 L2's grants, 2026-12-04: its SSO apply was refused); a
# managed policy holds 6,144, and a role takes 10 (IAM quotas). The plan role and the apply role share the reads.
# Every plan holds every rendered policy under its limit with a margin (scripts/deploy/aws-stack.py oversized).
locals {
  ci_policies = {
    read     = { document = data.aws_iam_policy_document.plan.json, purpose = "what a plan reads" }
    services = { document = data.aws_iam_policy_document.apply_services.json, purpose = "the services the stacks run on and their states" }
    keys     = { document = data.aws_iam_policy_document.apply_keys.json, purpose = "the stacks' SSM parameters and customer managed keys" }
    nat      = { document = data.aws_iam_policy_document.apply_nat.json, purpose = "the NAT instance, held to the project's tag" }
    identity = { document = data.aws_iam_policy_document.apply_identity.json, purpose = "the stacks' roles and policies, under the boundary" }
    guards   = { document = data.aws_iam_policy_document.apply_guards.json, purpose = "what an apply may never do" }
  }
  # Each role's policies: the plan role reads, the apply role reads and applies.
  ci_attachments = {
    plan-read      = { role = aws_iam_role.plan.name, policy = "read" }
    apply-read     = { role = aws_iam_role.apply.name, policy = "read" }
    apply-services = { role = aws_iam_role.apply.name, policy = "services" }
    apply-keys     = { role = aws_iam_role.apply.name, policy = "keys" }
    apply-nat      = { role = aws_iam_role.apply.name, policy = "nat" }
    apply-identity = { role = aws_iam_role.apply.name, policy = "identity" }
    apply-guards   = { role = aws_iam_role.apply.name, policy = "guards" }
  }
}

resource "aws_iam_policy" "ci" {
  for_each    = local.ci_policies
  name        = "${trim(local.ci.path, "/")}-${each.key}"
  path        = local.ci.path
  description = "The CI roles' ${each.value.purpose} (root ADR-0627)."
  policy      = each.value.document
}

resource "aws_iam_role_policy_attachment" "ci" {
  for_each   = local.ci_attachments
  role       = each.value.role
  policy_arn = aws_iam_policy.ci[each.value.policy].arn
}
