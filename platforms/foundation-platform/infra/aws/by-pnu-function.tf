# The function that answers the by-PNU documents of parcels, buildings and unit prices beside the work store they are
# written to (work.tf): the three by-PNU Workers' own source (services/foundation-by-pnu-gateway), built into one file
# before this stack is planned (.github/actions/by-pnu-function). It reads the served files and writes nothing. Its address
# and who may call it are in by-pnu-function-url.tf.
locals {
  by_pnu_function      = local.contract.by_pnu_function
  by_pnu_function_name = "${local.project}-by-pnu-gateway"
  # What the front may be answered from: the work store's served places, never a handoff or a gate's sample.
  by_pnu_served = [for prefix in local.contract.collect.work_store.prefixes : prefix if startswith(prefix, "serving/")]
}

data "archive_file" "by_pnu_function" {
  type        = "zip"
  output_path = "${path.module}/.build/by-pnu-function.zip"
  source {
    filename = "index.mjs"
    content  = file("${path.module}/../../services/foundation-by-pnu-gateway/dist/index.mjs")
  }
}

resource "aws_iam_role" "by_pnu_function" {
  name                 = local.by_pnu_function_name
  assume_role_policy   = data.aws_iam_policy_document.lambda_assume.json
  permissions_boundary = local.workload_boundary
}

resource "aws_cloudwatch_log_group" "by_pnu_function" {
  name              = "/aws/lambda/${local.by_pnu_function_name}"
  retention_in_days = local.contract.logs.retention_days
}

data "aws_iam_policy_document" "by_pnu_function" {
  statement {
    sid       = "ReadTheServedFiles"
    actions   = ["s3:GetObject"]
    resources = [for prefix in local.by_pnu_served : "${local.work_bucket}/${prefix}*"]
  }
  # A missing file reads as 404, not 403, only with ListBucket (S3 GetObject's permissions).
  statement {
    sid       = "KnowAFileIsMissing"
    actions   = ["s3:ListBucket"]
    resources = [local.work_bucket]
    condition {
      test     = "StringLike"
      variable = "s3:prefix"
      values   = [for prefix in local.by_pnu_served : "${prefix}*"]
    }
  }
  statement {
    sid       = "WriteItsLog"
    actions   = ["logs:CreateLogStream", "logs:PutLogEvents"]
    resources = ["${aws_cloudwatch_log_group.by_pnu_function.arn}:*"]
  }
}

resource "aws_iam_role_policy" "by_pnu_function" {
  name   = "read-the-served-files"
  role   = aws_iam_role.by_pnu_function.id
  policy = data.aws_iam_policy_document.by_pnu_function.json
}

resource "aws_lambda_function" "by_pnu_gateway" {
  function_name    = local.by_pnu_function_name
  description      = "Answers the by-PNU documents from the work store."
  role             = aws_iam_role.by_pnu_function.arn
  runtime          = "nodejs24.x"
  architectures    = ["arm64"]
  handler          = "index.handler"
  filename         = data.archive_file.by_pnu_function.output_path
  source_code_hash = data.archive_file.by_pnu_function.output_base64sha256
  timeout          = local.by_pnu_function.timeout_seconds
  memory_size      = local.by_pnu_function.memory_mb
  # The most instances at once, so a flood is refused here and does not take the account's other functions' share.
  reserved_concurrent_executions = local.by_pnu_function.reserved_concurrency
  environment {
    variables = { WORK_BUCKET = local.contract.collect.work_store.bucket }
  }
  logging_config {
    log_format = "Text"
    log_group  = aws_cloudwatch_log_group.by_pnu_function.name
  }
  depends_on = [aws_iam_role_policy.by_pnu_function]
}
