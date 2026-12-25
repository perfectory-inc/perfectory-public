# The role of the runs that read how long each source has delivered nothing (orchestration source_delivery.py), under the
# run path Dagster may pass (dagster.tf). They have no object storage, so the role reads the foundation database's
# runtime secret and nothing else.

resource "aws_iam_role" "source_delivery" {
  name                 = "${local.project}-${local.contract.source_delivery.role}"
  path                 = local.contract.ecs.run_role_path
  assume_role_policy   = data.aws_iam_policy_document.ecs_tasks_assume.json
  permissions_boundary = local.workload_boundary
}

data "aws_iam_policy_document" "source_delivery" {
  statement {
    sid       = "ReadTheDatabaseRole"
    actions   = ["secretsmanager:GetSecretValue"]
    resources = [data.aws_secretsmanager_secret.foundation_runtime.arn]
  }
}

resource "aws_iam_role_policy" "source_delivery" {
  name   = "source-delivery"
  role   = aws_iam_role.source_delivery.id
  policy = data.aws_iam_policy_document.source_delivery.json
}
