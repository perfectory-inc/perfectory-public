# The production checks' role (root ADR-0648, contract ci.check): a worker's read-only check of production runs in AWS
# as the check task, started by the private repository perfectory-ops (its run summaries and artifacts may carry
# row-level results; this repository's are public), never by a laptop's SSO session. Its role and trust are this
# layer's, as every CI role's; its policy is infra/aws-ci's, under the guard below.
#
# GitHub Free gives a private repository neither an environment nor a branch rule, so the trust is main's ref subject,
# which GitHub's token carries only for a run of main, and nothing there gates main as this repository's pull requests
# do. So what the role can ever do is held here, not by a merged change of infra/aws-ci: start the check task with its
# two roles in the platform's cluster, find the subnets and the security group to start it in, and read its log. A
# task's command can be overridden at run time and IAM has no condition on it, so what a check reads is bounded by the
# check task's own role (infra/aws), never by this one.

locals {
  check_subject = "repo:${local.repository.owner.login}@${local.repository.owner.id}/${local.ci.check.repository.name}@${local.ci.check.repository.id}:ref:${local.ci.check.ref}"
  check_task    = "arn:aws:ecs:${local.region}:${local.account}:task-definition/${local.ci.check.task.family}:*"
  check_roles   = ["arn:aws:iam::${local.account}:role/${local.ci.check.task.role}", "arn:aws:iam::${local.account}:role/${local.ci.check.task.execution_role}"]
  check_log     = "arn:aws:logs:${local.region}:${local.account}:log-group:${local.ci.check.task.log_group}:log-stream:*"
  cluster       = "arn:aws:ecs:${local.region}:${local.account}:cluster/${local.contract.ecs.cluster}"
  cluster_tasks = "arn:aws:ecs:${local.region}:${local.account}:task/${local.contract.ecs.cluster}/*"
}

data "aws_iam_policy_document" "check_trust" {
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
      values   = [local.check_subject]
    }
  }
}

resource "aws_iam_role" "check" {
  name                 = local.ci.check.role
  path                 = local.ci.path
  description          = "Assumed by main of ${local.ci.check.repository.full_name}: starts the production check task and reads its log (root ADR-0648)."
  assume_role_policy   = data.aws_iam_policy_document.check_trust.json
  max_session_duration = local.ci.check.session_minutes * 60
  permissions_boundary = aws_iam_policy.ceiling.arn
}

# Each a deny, so no allow infra/aws-ci gives the role reaches past it; the role cannot take it off (the ceiling's
# NeverTheCiRolesThemselves and NeverTheRoot), nor can the IAM pipeline role (iam.tf NeverDetachTheFixedLayersPolicies).
data "aws_iam_policy_document" "check_guard" {
  statement {
    sid         = "OnlyStartTheCheckAndReadItsLog"
    effect      = "Deny"
    not_actions = ["ec2:DescribeSecurityGroups", "ec2:DescribeSubnets", "ec2:DescribeVpcs", "ecs:DescribeTasks", "ecs:RunTask", "ecs:TagResource", "iam:PassRole", "logs:GetLogEvents"]
    resources   = ["*"]
  }
  statement {
    sid           = "OnlyTheCheckTask"
    effect        = "Deny"
    actions       = ["ecs:RunTask"]
    not_resources = [local.check_task]
  }
  # Fails closed: a request without the key (none names no cluster) is refused too, as ArnNotEquals is true on it.
  statement {
    sid       = "OnlyInThePlatformsCluster"
    effect    = "Deny"
    actions   = ["ecs:RunTask"]
    resources = ["*"]
    condition {
      test     = "ArnNotEquals"
      variable = "ecs:cluster"
      values   = [local.cluster]
    }
  }
  statement {
    sid           = "OnlyThePlatformsTasks"
    effect        = "Deny"
    actions       = ["ecs:DescribeTasks"]
    not_resources = [local.cluster_tasks]
  }
  # An override of the task's roles is passed as well, so the check runs as its own roles or not at all.
  statement {
    sid           = "OnlyTheCheckTasksRoles"
    effect        = "Deny"
    actions       = ["iam:PassRole"]
    not_resources = local.check_roles
  }
  statement {
    sid       = "OnlyToTheTasks"
    effect    = "Deny"
    actions   = ["iam:PassRole"]
    resources = ["*"]
    condition {
      test     = "StringNotEquals"
      variable = "iam:PassedToService"
      values   = ["ecs-tasks.amazonaws.com"]
    }
  }
  # The task definition's tags go on the task it starts, and on nothing else.
  statement {
    sid       = "TagsOnlyAsTheCheckStarts"
    effect    = "Deny"
    actions   = ["ecs:TagResource"]
    resources = ["*"]
    condition {
      test     = "StringNotEquals"
      variable = "ecs:CreateAction"
      values   = ["RunTask"]
    }
  }
  statement {
    sid           = "OnlyTheChecksLog"
    effect        = "Deny"
    actions       = ["logs:GetLogEvents"]
    not_resources = [local.check_log]
  }
}

resource "aws_iam_policy" "check_guard" {
  name        = "${trim(local.ci.root.path, "/")}-check-guard"
  path        = local.ci.root.path
  description = "What the production checks' role can ever do: start the check task with its own roles and read its log (root ADR-0648)."
  policy      = data.aws_iam_policy_document.check_guard.json
}

resource "aws_iam_role_policy_attachment" "check_guard" {
  role       = aws_iam_role.check.name
  policy_arn = aws_iam_policy.check_guard.arn
}

output "check_role_arn" {
  value = aws_iam_role.check.arn
}
