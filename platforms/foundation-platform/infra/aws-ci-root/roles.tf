# The CI's roles (root ADR-0627 §2, ADR-0640): who may assume each is this layer's, what each may do is infra/aws-ci's.
# A role, its trust, its session and its boundary are set here with the SSO profile; the IAM pipeline role writes only
# their policies (iam.tf), under the ceiling every one of them carries. So no merged change can make a CI role, or
# make one trust anything but this repository's subject on main or a pull request (2026-12-05 review of PR-1: a role
# the pipeline could make would take whatever trust the change gave it).
#
# Each trusts GitHub's token for one subject: the plan role a pull request's run and the merge queue's (and main's apply environment, for the
# self-check after an apply of infra/aws-ci, root ADR-0640 D4: it reads only what the apply role there reads already,
# and never the IAM pipeline's environment, whose job runs no third-party provider), the apply and canary roles main's
# environment, the Cloudflare, alarm and audit writer roles their own environments on main (tools/github/environments.json). The plan workflow asks for no token on a fork's pull request,
# and a fork's run waits for a maintainer's approval before it starts (tools/github/fork-pr-approval.json).
# Made by infra/aws-ci until root ADR-0640, and adopted as they were.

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
      values   = ["${local.subject}:${local.ci.plan.event}", "${local.subject}:environment:${local.ci.environment}"]
    }
  }

  # The merge queue's run of the same plan (W136, 2026-12-15): a pull request's plan is made against the main it was
  # opened on, so two changes that each fit passed alone and broke main's apply together (#2368 and #2381 filled the CI
  # apply role's services policy past 90 %, aws-apply red from 2026-12-12 01:36Z for three days). The queue's run plans
  # the pull request on the main it merges into. Its subject names a branch GitHub's merge queue makes, one per entry
  # (gh-readonly-queue/main/pr-<number>-<sha>), so only that prefix matches. What it widens, and why that is no more
  # reach (2026-12-15 security review): whoever can push could name such a branch, and already gets this role by
  # opening a pull request; a fork's pull request never gets a token for its own run (GitHub gives none), but in the
  # queue its change runs with this role, because a maintainer put it there to land on main, where the apply role, a
  # superset of this one, runs it minutes later. No check in the workflow could narrow it: the queue runs the
  # workflow of the change itself. The role reads only.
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
      test     = "StringLike"
      variable = "${local.ci.oidc.issuer}:sub"
      values   = ["${local.subject}:ref:${local.ci.plan.merge_queue_ref}"]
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

data "aws_iam_policy_document" "environment_trust" {
  for_each = toset([local.ci.cloudflare.environment, local.ci.alarm.environment, local.ci.audit.environment])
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

resource "aws_iam_role" "plan" {
  name                 = local.ci.plan.role
  path                 = local.ci.path
  description          = "Assumed by a pull request's workflow of ${local.repository.full_name}: reads what the AWS stacks manage, to plan them (root ADR-0627)."
  assume_role_policy   = data.aws_iam_policy_document.plan_trust.json
  max_session_duration = local.ci.plan.session_minutes * 60
  permissions_boundary = aws_iam_policy.ceiling.arn
}

resource "aws_iam_role" "apply" {
  name                 = local.ci.apply.role
  path                 = local.ci.path
  description          = "Assumed by main's environment ${local.ci.environment} of ${local.repository.full_name}: applies the stacks CI applies (root ADR-0627)."
  assume_role_policy   = data.aws_iam_policy_document.apply_trust.json
  max_session_duration = local.ci.apply.session_minutes * 60
  permissions_boundary = aws_iam_policy.ceiling.arn
}

resource "aws_iam_role" "canary" {
  name                 = local.ci.canary.role
  path                 = local.ci.path
  description          = "Assumed by main's environment ${local.ci.environment} of ${local.repository.full_name}: reads the Lakekeeper canary's R2 credential (root ADR-0633)."
  assume_role_policy   = data.aws_iam_policy_document.apply_trust.json
  max_session_duration = local.ci.canary.session_minutes * 60
  permissions_boundary = aws_iam_policy.ceiling.arn
}

resource "aws_iam_role" "cloudflare" {
  name                 = local.ci.cloudflare.role
  path                 = local.ci.path
  description          = "Assumed by main's environment ${local.ci.cloudflare.environment} of ${local.repository.full_name}: applies the edge stacks and the front door (W123)."
  assume_role_policy   = data.aws_iam_policy_document.environment_trust[local.ci.cloudflare.environment].json
  max_session_duration = local.ci.cloudflare.session_minutes * 60
  permissions_boundary = aws_iam_policy.ceiling.arn
}

resource "aws_iam_role" "alarm" {
  name                 = local.ci.alarm.role
  path                 = local.ci.path
  description          = "Assumed by main's environment ${local.ci.alarm.environment} of ${local.repository.full_name}: tells the platform's alarm topic (W123)."
  assume_role_policy   = data.aws_iam_policy_document.environment_trust[local.ci.alarm.environment].json
  max_session_duration = local.ci.alarm.session_minutes * 60
  permissions_boundary = aws_iam_policy.ceiling.arn
}

# The audit chain's GitHub events are written by a role of their own (root ADR-0642's 2026-12-09 addendum): the apply
# role, which the chain watches, writes none of its own inputs, and cannot assume this one (its guards refuse every
# assume) nor change it (this layer's, as every CI role).
resource "aws_iam_role" "audit" {
  name                 = local.ci.audit.role
  path                 = local.ci.path
  description          = "Assumed by main's environment ${local.ci.audit.environment} of ${local.repository.full_name}: adds GitHub's events to the audit bucket, create-only (root ADR-0642)."
  assume_role_policy   = data.aws_iam_policy_document.environment_trust[local.ci.audit.environment].json
  max_session_duration = local.ci.audit.session_minutes * 60
  permissions_boundary = aws_iam_policy.ceiling.arn
}

output "plan_role_arn" {
  value = aws_iam_role.plan.arn
}

output "apply_role_arn" {
  value = aws_iam_role.apply.arn
}

output "canary_role_arn" {
  value = aws_iam_role.canary.arn
}

output "cloudflare_role_arn" {
  value = aws_iam_role.cloudflare.arn
}

output "alarm_role_arn" {
  value = aws_iam_role.alarm.arn
}

output "audit_role_arn" {
  value = aws_iam_role.audit.arn
}
