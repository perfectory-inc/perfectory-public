# The maintenance runs' role (root ADR-0632): the maintenance code location's runs carry it (their run tags'
# ecs/task_overrides, orchestration/dagster/maintenance/definitions.py), under the contract's run path, which is the
# only path Dagster may pass (dagster.tf). It reads one secret: the maintenance principal's catalog client slot, whose
# own policy refuses every other reader (infra/aws-lakekeeper identity.tf). Storage is reached with the credentials the
# catalog vends per table, never a key of its own (root ADR-0624 §5-2).

resource "aws_iam_role" "maintenance" {
  name                 = "${local.project}-${local.contract.maintenance.role}"
  path                 = local.contract.ecs.run_role_path
  assume_role_policy   = data.aws_iam_policy_document.ecs_tasks_assume.json
  permissions_boundary = local.workload_boundary
}

data "aws_iam_policy_document" "maintenance" {
  # A Secrets Manager ARN ends in six characters of its own, hence the one wildcard.
  statement {
    sid       = "ReadItsCatalogClient"
    actions   = ["secretsmanager:GetSecretValue"]
    resources = ["arn:aws:secretsmanager:${local.contract.region}:${local.contract.account.id}:secret:${local.lakekeeper_name}/principal-${local.contract.maintenance.principal}-??????"]
  }
}

resource "aws_iam_role_policy" "maintenance" {
  name   = "maintenance"
  role   = aws_iam_role.maintenance.id
  policy = data.aws_iam_policy_document.maintenance.json
}

output "maintenance_role" {
  value = aws_iam_role.maintenance.arn
}
