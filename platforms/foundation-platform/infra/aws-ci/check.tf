# The production checks' role (root ADR-0648; contract ci.check): main of the private repository perfectory-ops starts the
# check launcher, reads its runs, reads the check's log, and lists and reads a load test's files (root ADR-0649 PR B). The role and its trust are the fixed layer's
# (infra/aws-ci-root check.tf), whose guard refuses the role anything past these three.

locals {
  check_launcher = "arn:aws:states:${local.region}:${local.account}:stateMachine:${local.ci.check.launcher}"
}

data "aws_iam_policy_document" "check" {
  statement {
    sid       = "StartTheCheckLauncher"
    actions   = ["states:StartExecution"]
    resources = [local.check_launcher]
  }
  statement {
    sid       = "ReadItsRuns"
    actions   = ["states:DescribeExecution"]
    resources = ["arn:aws:states:${local.region}:${local.account}:execution:${local.ci.check.launcher}:*"]
  }
  statement {
    sid       = "ReadTheChecksLog"
    actions   = ["logs:GetLogEvents"]
    resources = ["arn:aws:logs:${local.region}:${local.account}:log-group:${local.ci.check.task.log_group}:log-stream:*"]
  }
  statement {
    sid       = "ListTheLoadResults"
    actions   = ["s3:ListBucket"]
    resources = [local.load_results_bucket]
    condition {
      test     = "StringLike"
      variable = "s3:prefix"
      values   = ["${local.contract.checks.load.results.prefix}*"]
    }
  }
  statement {
    sid       = "ReadTheLoadResults"
    actions   = ["s3:GetObject"]
    resources = ["${local.load_results_bucket}/${local.contract.checks.load.results.prefix}*"]
  }
}

resource "aws_iam_role_policy" "check" {
  name   = "check"
  role   = local.ci.check.role
  policy = data.aws_iam_policy_document.check.json
}
