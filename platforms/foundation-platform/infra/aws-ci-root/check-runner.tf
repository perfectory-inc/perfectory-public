# The production checks' runner (owner 2026-12-15, W136; contract ci.check.runner): prod-check's jobs run on an AWS
# CodeBuild-hosted GitHub Actions runner in this account, not on GitHub's hosted runners, whose 20 concurrent jobs the
# organization's Free plan shares with the public repository's CI. One ephemeral ARM container per job.
#
# In this layer, as the check role is (check.tf): main of perfectory-ops has no pull request gate, so what runs a job of
# it is held here, never by a merged change of a CI stack; the guard (ai-node.tf NeverTheCheckRunner) refuses every CI
# role a write to CodeBuild, the connection and the runner's log group. The runner reads nothing: its role writes its
# own build log and uses the connection. A check's reads stay the check role's (OIDC, main only) and the check task's,
# so a job of another branch that lands here gets no read.
#
# GitHub reaches the project through the AWS Connector for GitHub app (CodeConnections, no stored token). The
# connection is made PENDING; an owner of the organization completes it once in the console (Developer Tools,
# Connections, "Update pending connection"), installing the app on perfectory-ops alone. The project and its webhook
# need it AVAILABLE, so they follow its status (count): the apply after the handshake makes them, with no second
# change. A plan never fails on that status (a precondition did, and stopped every pull request's ci-root plan while
# the connection was PENDING, 2026-12-15 17:40Z). The connection is in the state since 2026-12-15, so its status is
# known when a plan reads it; an account without it applies the connection first (-target), as the runbook says.

locals {
  runner         = local.ci.check.runner
  runner_project = "arn:aws:codebuild:${local.region}:${local.account}:project/${local.runner.project}"
  runner_log     = "arn:aws:logs:${local.region}:${local.account}:log-group:${local.runner.log_group}"
  # GitHub accepted the connection (the owner's one console handshake).
  runner_connected = aws_codeconnections_connection.check_runner.connection_status == "AVAILABLE"

  # What no CI role (ai-node.tf NeverTheCheckRunner) and no other workload role (boundaries.tf) may do to the runner:
  # make, change, start or delete a project, a webhook or a connection (by both of its prefixes), or take its token,
  # and write the runner's log group. Reads stay, for the fixed layer's plan.
  check_runner_writes = [
    "codebuild:BatchDelete*",
    "codebuild:Create*",
    "codebuild:Delete*",
    "codebuild:Import*",
    "codebuild:Put*",
    "codebuild:Retry*",
    "codebuild:Start*",
    "codebuild:Stop*",
    "codebuild:Update*",
    "codeconnections:Create*",
    "codeconnections:Delete*",
    "codeconnections:GetConnectionToken",
    "codeconnections:Pass*",
    "codeconnections:Tag*",
    "codeconnections:Untag*",
    "codeconnections:Update*",
    "codeconnections:Use*",
    "codestar-connections:Create*",
    "codestar-connections:Delete*",
    "codestar-connections:GetConnectionToken",
    "codestar-connections:Pass*",
    "codestar-connections:Tag*",
    "codestar-connections:Untag*",
    "codestar-connections:Update*",
    "codestar-connections:Use*",
  ]

  check_runner_log_writes = ["logs:Associate*", "logs:Create*", "logs:Delete*", "logs:Disassociate*", "logs:Put*", "logs:Tag*", "logs:Untag*"]
}

resource "aws_codeconnections_connection" "check_runner" {
  name          = local.runner.connection
  provider_type = "GitHub"
}

resource "aws_cloudwatch_log_group" "check_runner" {
  name              = local.runner.log_group
  retention_in_days = local.runner.log_retention_days
}

# CodeBuild, for this project alone (the confused deputy's two conditions).
data "aws_iam_policy_document" "check_runner_trust" {
  statement {
    actions = ["sts:AssumeRole"]
    principals {
      type        = "Service"
      identifiers = ["codebuild.amazonaws.com"]
    }
    condition {
      test     = "StringEquals"
      variable = "aws:SourceAccount"
      values   = [local.account]
    }
    condition {
      test     = "ArnEquals"
      variable = "aws:SourceArn"
      values   = [local.runner_project]
    }
  }
}

resource "aws_iam_role" "check_runner" {
  name                 = local.runner.role
  path                 = local.ci.root.path
  description          = "CodeBuild's role for the production checks' runner: its own build log and the GitHub connection, nothing else (contract ci.check.runner)."
  assume_role_policy   = data.aws_iam_policy_document.check_runner_trust.json
  permissions_boundary = aws_iam_policy.workload_boundary.arn
}

data "aws_iam_policy_document" "check_runner" {
  statement {
    sid       = "WriteItsBuildLog"
    actions   = ["logs:CreateLogStream", "logs:PutLogEvents"]
    resources = ["${local.runner_log}:log-stream:*"]
  }
  statement {
    sid       = "UseTheConnection"
    actions   = ["codeconnections:GetConnection", "codeconnections:GetConnectionToken"]
    resources = [aws_codeconnections_connection.check_runner.arn]
  }
}

resource "aws_iam_policy" "check_runner" {
  name        = "${trim(local.ci.root.path, "/")}-check-runner"
  path        = local.ci.root.path
  description = "The production checks' runner: its own build log and the GitHub connection (contract ci.check.runner)."
  policy      = data.aws_iam_policy_document.check_runner.json
}

resource "aws_iam_role_policy_attachment" "check_runner" {
  role       = aws_iam_role.check_runner.name
  policy_arn = aws_iam_policy.check_runner.arn
}

# A runner project: the source is the private repository, and CodeBuild replaces the buildspec with the runner's own
# start (CodeBuild user guide, "Tutorial: Configure a CodeBuild-hosted GitHub Actions runner"). No VPC, no privileged
# mode, no cache, no artifact.
resource "aws_codebuild_project" "check_runner" {
  count                  = local.runner_connected ? 1 : 0
  name                   = local.runner.project
  description            = "The production checks' GitHub Actions runner: jobs of ${local.ci.check.repository.full_name}'s ${local.runner.workflow} workflow (root ADR-0648)."
  service_role           = aws_iam_role.check_runner.arn
  build_timeout          = local.runner.build_timeout_minutes
  queued_timeout         = local.runner.queued_timeout_minutes
  concurrent_build_limit = local.runner.concurrent_builds

  artifacts {
    type = "NO_ARTIFACTS"
  }

  environment {
    type                        = local.runner.environment.type
    compute_type                = local.runner.environment.compute_type
    image                       = local.runner.environment.image
    image_pull_credentials_type = "CODEBUILD"
    privileged_mode             = false
  }

  source {
    type            = "GITHUB"
    location        = "https://github.com/${local.ci.check.repository.full_name}.git"
    git_clone_depth = 1
    auth {
      type     = "CODECONNECTIONS"
      resource = aws_codeconnections_connection.check_runner.arn
    }
  }

  logs_config {
    cloudwatch_logs {
      group_name = aws_cloudwatch_log_group.check_runner.name
    }
  }

  depends_on = [aws_iam_role_policy_attachment.check_runner]
}

# A queued job of the workflow, and nothing else, starts a build.
resource "aws_codebuild_webhook" "check_runner" {
  count        = local.runner_connected ? 1 : 0
  project_name = aws_codebuild_project.check_runner[0].name
  build_type   = "BUILD"
  filter_group {
    filter {
      type    = "EVENT"
      pattern = "WORKFLOW_JOB_QUEUED"
    }
    filter {
      type    = "WORKFLOW_NAME"
      pattern = "^${local.runner.workflow}$"
    }
  }
}

output "check_runner_connection_status" {
  value = aws_codeconnections_connection.check_runner.connection_status
}
