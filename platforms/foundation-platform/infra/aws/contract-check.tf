# The role of the run that judges named tables by their data contracts as they stand (orchestration contract_check.py),
# under the run path Dagster may pass (dagster.tf). It reads the checks' reader principal's client (check.tf
# check_catalog_client), which selects every declared table and writes none, and of tables at AWS Glue reads as much
# (lakehouse-tables.tf read_tables), and nothing else.

resource "aws_iam_role" "contract_check" {
  name                 = "${local.project}-${local.contract.contract_check.role}"
  path                 = local.contract.ecs.run_role_path
  assume_role_policy   = data.aws_iam_policy_document.ecs_tasks_assume.json
  permissions_boundary = local.workload_boundary
}

data "aws_iam_policy_document" "contract_check" {
  source_policy_documents = [data.aws_iam_policy_document.read_tables.json]
  statement {
    sid       = "ReadTheReadersCatalogClient"
    actions   = ["ssm:GetParameters"]
    resources = local.check_catalog_client
  }
  # The parameters' key hands the run roles' decryption to their IAM (infra/aws-lakekeeper parameters.tf
  # DelegateTheRunRoles).
  statement {
    sid       = "DecryptItsClientSecret"
    actions   = ["kms:Decrypt"]
    resources = ["arn:aws:kms:${local.contract.region}:${local.contract.account.id}:key/*"]
    condition {
      test     = "StringEquals"
      variable = "kms:ViaService"
      values   = ["ssm.${local.contract.region}.amazonaws.com"]
    }
    condition {
      test     = "StringEquals"
      variable = "kms:EncryptionContext:PARAMETER_ARN"
      values   = ["${local.lakekeeper_parameters}/principal/${local.contract.checks.catalog_principal}/client_secret"]
    }
  }
}

resource "aws_iam_role_policy" "contract_check" {
  name   = "contract-check"
  role   = aws_iam_role.contract_check.id
  policy = data.aws_iam_policy_document.contract_check.json
}
