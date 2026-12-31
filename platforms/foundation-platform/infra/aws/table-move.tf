# The role of the runs that take the tables to AWS Glue's catalog (orchestration table_move.py), under the run path Dagster
# may pass (dagster.tf). It reads the catalog in use as the checks' reader principal, which writes nothing there (check.tf
# check_catalog_client), and at Glue makes and moves tables and adds their files. What it takes away is a check's or a
# trial's, whose names end in _smoke. For the reshape it starts the maintenance's Spark task (maintenance.tf). It goes once
# the tables have moved.

resource "aws_iam_role" "table_move" {
  name                 = "${local.project}-${local.contract.table_move.role}"
  path                 = local.contract.ecs.run_role_path
  assume_role_policy   = data.aws_iam_policy_document.ecs_tasks_assume.json
  permissions_boundary = local.workload_boundary
}

data "aws_iam_policy_document" "table_move" {
  source_policy_documents = [data.aws_iam_policy_document.maintenance.json]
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
  statement {
    sid       = "MakeAndMoveTheTables"
    actions   = ["glue:CreateTable", "glue:GetCatalog", "glue:GetDatabase", "glue:GetTable", "glue:GetTables", "glue:UpdateTable"]
    resources = concat(local.glue_over_tables, local.glue_tables)
  }
  statement {
    sid       = "ListTheTablesFiles"
    actions   = ["s3:ListBucket"]
    resources = [local.tables_home]
  }
  statement {
    sid       = "AddTheTablesFiles"
    actions   = ["s3:AbortMultipartUpload", "s3:GetObject", "s3:PutObject"]
    resources = ["${local.tables_files}/*"]
  }
  statement {
    sid       = "LetAChecksOrATrialsTableGo"
    actions   = ["glue:DeleteTable"]
    resources = concat(local.glue_over_tables, [for tables in local.glue_tables : "${tables}_smoke"])
  }
  statement {
    sid       = "DeleteAChecksFiles"
    actions   = ["s3:DeleteObject"]
    resources = ["${local.tables_files}/silver/*_smoke-*"]
  }
}

resource "aws_iam_role_policy" "table_move" {
  name   = "table-move"
  role   = aws_iam_role.table_move.id
  policy = data.aws_iam_policy_document.table_move.json
}
