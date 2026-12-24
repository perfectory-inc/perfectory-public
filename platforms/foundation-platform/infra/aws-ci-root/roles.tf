# The CI's roles: who may assume each is this layer's, what each may do is infra/aws-ci's.
# A role, its trust, its session and its boundary are set here with the SSO profile; the IAM pipeline role writes only
# their policies (iam.tf), under the ceiling every one of them carries. So no merged change can make a CI role, or
# make one trust anything but this repository's subject on main or a worker branch (2026-12-05 review of PR-1: a role
# the pipeline could make would take whatever trust the change gave it).
#
# Each trusts GitHub's token for one subject: the plan role a worker branch's push (and main's apply environment, for the
# self-check after an apply of infra/aws-ci: it reads only what the apply role there reads already,
# and never the IAM pipeline's environment, whose job runs no third-party provider), the apply and canary roles main's
# environment, the Cloudflare, alarm and audit writer roles their own environments on main (tools/github/environments.json). A fork
# pushes no branch of this repository, so its change gets no token.
# Made by infra/aws-ci until this fixed layer took them over, and adopted as they were.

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
      values   = ["${local.subject}:environment:${local.ci.environment}"]
    }
  }

  # A worker branch's push (contract ci.plan.branch_ref): before launch main takes direct pushes and no pull request or
  # merge queue runs, so the branch's push is where a change is planned before it lands. Its subject
  # names the branch (ref:refs/heads/w/<name>), so only that prefix matches. Why that is no more reach (coordinator
  # 2026-12-18): whoever can push a worker branch can push main, whose apply role, a superset of this one, runs the
  # change minutes later; a fork pushes no branch here. The role reads only. Once the launch gate is on
  # (tools/github/main-launch-gate.json), the merge queue's group (contract ci.plan.queue_ref) plans too: only GitHub
  # creates those refs (the non-main firewall), for pull requests a maintainer queued.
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
      values   = ["${local.subject}:ref:${local.ci.plan.branch_ref}", "${local.subject}:ref:${local.ci.plan.queue_ref}"]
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
  description          = "Assumed by a worker branch's push of ${local.repository.full_name}: reads what the AWS stacks manage, to plan them."
  assume_role_policy   = data.aws_iam_policy_document.plan_trust.json
  max_session_duration = local.ci.plan.session_minutes * 60
  permissions_boundary = aws_iam_policy.ceiling.arn
}

resource "aws_iam_role" "apply" {
  name                 = local.ci.apply.role
  path                 = local.ci.path
  description          = "Assumed by main's environment ${local.ci.environment} of ${local.repository.full_name}: applies the stacks CI applies."
  assume_role_policy   = data.aws_iam_policy_document.apply_trust.json
  max_session_duration = local.ci.apply.session_minutes * 60
  permissions_boundary = aws_iam_policy.ceiling.arn
}

resource "aws_iam_role" "canary" {
  name                 = local.ci.canary.role
  path                 = local.ci.path
  description          = "Assumed by main's environment ${local.ci.environment} of ${local.repository.full_name}: reads the Lakekeeper canary's R2 credential."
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

# The audit chain's GitHub events are written by a role of their own: the apply
# role, which the chain watches, writes none of its own inputs, and cannot assume this one (its guards refuse every
# assume) nor change it (this layer's, as every CI role).
resource "aws_iam_role" "audit" {
  name                 = local.ci.audit.role
  path                 = local.ci.path
  description          = "Assumed by main's environment ${local.ci.audit.environment} of ${local.repository.full_name}: adds GitHub's events to the audit bucket, create-only."
  assume_role_policy   = data.aws_iam_policy_document.environment_trust[local.ci.audit.environment].json
  max_session_duration = local.ci.audit.session_minutes * 60
  permissions_boundary = aws_iam_policy.ceiling.arn
}

# The images' pusher (contract ci.images): one environment on main, and only the release workflow's own file.
data "aws_iam_policy_document" "images_trust" {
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
      values   = ["${local.subject}:environment:${local.ci.images.environment}"]
    }
    condition {
      test     = "StringEquals"
      variable = "${local.ci.oidc.issuer}:job_workflow_ref"
      values   = ["${local.repository.full_name}/${local.ci.images.workflow}@refs/heads/main"]
    }
  }
}

resource "aws_iam_role" "images" {
  name                 = local.ci.images.role
  path                 = local.ci.path
  description          = "Assumed by main's environment ${local.ci.images.environment} of ${local.repository.full_name}: pushes the release's images."
  assume_role_policy   = data.aws_iam_policy_document.images_trust.json
  max_session_duration = local.ci.images.session_minutes * 60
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

output "images_role_arn" {
  value = aws_iam_role.images.arn
}
