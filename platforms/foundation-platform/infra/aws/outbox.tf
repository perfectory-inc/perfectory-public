# The catalog outbox's relay on AWS (root ADR-0636): its runs' role, under the run path Dagster may pass (dagster.tf).
# The relay runs with no object storage, so it reads the foundation database's runtime secret and nothing else.

resource "aws_iam_role" "outbox_relay" {
  name                 = "${local.project}-${local.contract.outbox.role}"
  path                 = local.contract.ecs.run_role_path
  assume_role_policy   = data.aws_iam_policy_document.ecs_tasks_assume.json
  permissions_boundary = local.workload_boundary
}

data "aws_iam_policy_document" "outbox_relay" {
  statement {
    sid       = "ReadTheDatabaseRole"
    actions   = ["secretsmanager:GetSecretValue"]
    resources = [aws_secretsmanager_secret.foundation_runtime.arn]
  }
}

resource "aws_iam_role_policy" "outbox_relay" {
  name   = "outbox-relay"
  role   = aws_iam_role.outbox_relay.id
  policy = data.aws_iam_policy_document.outbox_relay.json
}
