# The production checks' role (root ADR-0648, contract ci.check): a worker's read-only check of production runs in AWS
# as the check task, started by the private repository perfectory-ops (its run summaries and artifacts may carry
# row-level results; this repository's are public), never by a laptop's SSO session. Its role and trust are this
# layer's, as every CI role's; its policy is infra/aws-ci's, under the guard below.
#
# GitHub Free gives a private repository neither an environment nor a branch rule, so the trust is main's ref subject,
# which GitHub's token carries only for a run of main, and nothing there gates main as this repository's pull requests
# do. So what the role can ever do is held here, not by a merged change of infra/aws-ci: start the check launcher, read
# its runs and the check's log, and list and read a load test's files (root ADR-0649 PR B: one bucket, one prefix, which
# only the load task writes and which expires; the files are a run's samples and reports, no workload's data). It
# never calls RunTask: a RunTask caller may override a container's command,
# environment and roles, and IAM has no condition on an override. The launcher (Step Functions' ECS RunTask
# integration, infra/aws) fixes the task definition, its network and its capacity, admits only a declared check and
# puts nothing into the task but that check's name and its arguments, which the task's fixed entry point, the check
# runner, reads.

locals {
  check_subject    = "repo:${local.repository.owner.login}@${local.repository.owner.id}/${local.ci.check.repository.name}@${local.ci.check.repository.id}:ref:${local.ci.check.ref}"
  check_launcher   = "arn:aws:states:${local.region}:${local.account}:stateMachine:${local.ci.check.launcher}"
  check_executions = "arn:aws:states:${local.region}:${local.account}:execution:${local.ci.check.launcher}:*"
  check_log        = "arn:aws:logs:${local.region}:${local.account}:log-group:${local.ci.check.task.log_group}:log-stream:*"
  # A load test's files (root ADR-0649 PR B, contract checks.load.results): the bucket, and the objects under its prefix.
  check_results         = "arn:aws:s3:::${local.contract.checks.load.results.bucket}"
  check_results_objects = "${local.check_results}/${local.contract.checks.load.results.prefix}*"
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
  description          = "Assumed by main of ${local.ci.check.repository.full_name}: starts the production check launcher and reads its runs and the check's log (root ADR-0648)."
  assume_role_policy   = data.aws_iam_policy_document.check_trust.json
  max_session_duration = local.ci.check.session_minutes * 60
  permissions_boundary = aws_iam_policy.ceiling.arn
}

# Each a deny, so no allow infra/aws-ci gives the role reaches past it; the role cannot take it off (the ceiling's
# NeverTheCiRolesThemselves and NeverTheRoot), nor can the IAM pipeline role (iam.tf NeverDetachTheFixedLayersPolicies).
data "aws_iam_policy_document" "check_guard" {
  statement {
    sid         = "OnlyStartACheckAndReadItsResult"
    effect      = "Deny"
    not_actions = ["logs:GetLogEvents", "s3:GetObject", "s3:ListBucket", "states:DescribeExecution", "states:StartExecution"]
    resources   = ["*"]
  }
  statement {
    sid           = "OnlyTheCheckLauncher"
    effect        = "Deny"
    actions       = ["states:StartExecution"]
    not_resources = [local.check_launcher]
  }
  statement {
    sid           = "OnlyItsRuns"
    effect        = "Deny"
    actions       = ["states:DescribeExecution"]
    not_resources = [local.check_executions]
  }
  statement {
    sid           = "OnlyTheChecksLog"
    effect        = "Deny"
    actions       = ["logs:GetLogEvents"]
    not_resources = [local.check_log]
  }
  statement {
    sid           = "OnlyTheLoadResultsBucket"
    effect        = "Deny"
    actions       = ["s3:ListBucket"]
    not_resources = [local.check_results]
  }
  statement {
    sid           = "OnlyTheLoadResults"
    effect        = "Deny"
    actions       = ["s3:GetObject"]
    not_resources = [local.check_results_objects]
  }
}

resource "aws_iam_policy" "check_guard" {
  name        = "${trim(local.ci.root.path, "/")}-check-guard"
  path        = local.ci.root.path
  description = "What the production checks' role can ever do: start the check launcher, read its runs, the check's log and the load test's files (root ADR-0648, ADR-0649)."
  policy      = data.aws_iam_policy_document.check_guard.json
}

resource "aws_iam_role_policy_attachment" "check_guard" {
  role       = aws_iam_role.check.name
  policy_arn = aws_iam_policy.check_guard.arn
}

output "check_role_arn" {
  value = aws_iam_role.check.arn
}
