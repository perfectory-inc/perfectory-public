# The role of the runs that read how long each source has delivered nothing and tell the ledger what Bronze holds beyond it
# (orchestration source_delivery.py), under the run path Dagster may pass (dagster.tf): it reads the foundation database's
# runtime secret and asks the credential vendor through its own alias, on Bronze alone (collect.tf vendor_lanes).

resource "aws_lambda_alias" "source_delivery" {
  name             = local.contract.source_delivery.vend_alias
  function_name    = aws_lambda_function.r2_vend.function_name
  function_version = aws_lambda_function.r2_vend.version
}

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
  statement {
    sid       = "AskTheVendorForTheBronzeReader"
    actions   = ["lambda:InvokeFunction"]
    resources = [aws_lambda_alias.source_delivery.arn]
  }
}

resource "aws_iam_role_policy" "source_delivery" {
  name   = "source-delivery"
  role   = aws_iam_role.source_delivery.id
  policy = data.aws_iam_policy_document.source_delivery.json
}
