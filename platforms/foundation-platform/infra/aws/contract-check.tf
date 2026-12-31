# The role of the run that judges named tables by their data contracts as they stand (orchestration contract_check.py),
# under the run path Dagster may pass (dagster.tf). It enters the catalog as itself (check.tf
# catalog_entry), where it selects every declared table and writes none, and nothing else.

resource "aws_iam_role" "contract_check" {
  name                 = "${local.project}-${local.contract.contract_check.role}"
  path                 = local.contract.ecs.run_role_path
  assume_role_policy   = data.aws_iam_policy_document.ecs_tasks_assume.json
  permissions_boundary = local.workload_boundary
}

resource "aws_iam_role_policy" "contract_check" {
  name   = "contract-check"
  role   = aws_iam_role.contract_check.id
  policy = data.aws_iam_policy_document.catalog_entry.json
}
