# The by-PNU shadow read store (root ADR-0651, W142b): one DynamoDB table, the lanes whose bake projects their served
# packs of one 시도 into it (config/aws-platform.contract.json collect.lanes.<id>.environment SHADOW_TABLE, SHADOW_SIDO;
# services/foundation-outbox-publisher by_pnu_bake_lane/shadow.rs), and a read path in Seoul for the load test to
# compare with the packs (orchestration/load/read-paths.js, scenarios shadow_cold and shadow_soak).
#
# The read path is an API Gateway HTTP API whose Lambda integration names a credentials role: CI may not attach a
# resource policy to a function (ci.sharing refuses lambda:AddPermission and lambda:CreateFunctionUrlConfig in the
# ceiling and the workload boundary), so a function URL, or a CloudFront origin access control in front of one, is
# out (coordinator 2026-12-15). API Gateway assumes the role to invoke the function
# (https://docs.aws.amazon.com/apigateway/latest/developerguide/http-api-develop-integrations-lambda.html, credentials).
# A projection of the packs, rebuilt from them: no backup, no point-in-time recovery while it is a shadow.

locals {
  shadow = local.contract.by_pnu_shadow
  # The lanes that project into the table, found by their environment: the lane's contract line is the one place
  # that says it, and the bake reads it from there.
  shadow_table = "${local.project}-${local.shadow.table}"
  shadow_lanes = { for id, lane in local.collect.lanes : id => lane if try(lane.environment.SHADOW_TABLE, null) == local.shadow_table }
  # The served kind of each such lane, as the parcel gateway's path names it (/parcels/<kind>/by-pnu/<pnu>).
  shadow_kinds   = { for id, lane in local.shadow_lanes : jsondecode(file("${path.module}/../../config/r2-connections.contract.json")).by_pnu_lanes[lane.environment.LANE].kind => lane.environment.LANE }
  parcel_gateway = jsondecode(file("${path.module}/../../config/r2-connections.contract.json")).parcel_by_pnu_gateway
  shadow_reader  = "${local.project}-by-pnu-shadow-read"
}

resource "aws_dynamodb_table" "by_pnu_shadow" {
  name         = local.shadow_table
  billing_mode = "PAY_PER_REQUEST"
  hash_key     = "pnu"
  range_key    = "lane"
  attribute {
    name = "pnu"
    type = "S"
  }
  attribute {
    name = "lane"
    type = "S"
  }
  lifecycle {
    precondition {
      condition     = length(local.shadow_lanes) > 0
      error_message = "No lane names the shadow table in its environment (SHADOW_TABLE): the table would have no writer."
    }
  }
}

# Each projecting lane's run role writes and reads the table, nothing else of it.
data "aws_iam_policy_document" "shadow_lane" {
  statement {
    sid       = "ProjectIntoTheShadowTable"
    actions   = ["dynamodb:BatchWriteItem", "dynamodb:GetItem", "dynamodb:PutItem"]
    resources = [aws_dynamodb_table.by_pnu_shadow.arn]
  }
}

resource "aws_iam_role_policy" "shadow_lane" {
  for_each = local.shadow_lanes
  name     = "by-pnu-shadow"
  role     = aws_iam_role.lane[each.key].id
  policy   = data.aws_iam_policy_document.shadow_lane.json
}

resource "aws_cloudwatch_log_group" "by_pnu_shadow_read" {
  name              = "/aws/lambda/${local.shadow_reader}"
  retention_in_days = local.shadow.log_retention_days
}

resource "aws_iam_role" "by_pnu_shadow_read" {
  name                 = local.shadow_reader
  assume_role_policy   = data.aws_iam_policy_document.lambda_assume.json
  permissions_boundary = local.workload_boundary
}

data "aws_iam_policy_document" "by_pnu_shadow_read" {
  statement {
    sid       = "ReadTheShadowTable"
    actions   = ["dynamodb:GetItem"]
    resources = [aws_dynamodb_table.by_pnu_shadow.arn]
  }
  statement {
    sid       = "WriteItsLog"
    actions   = ["logs:CreateLogStream", "logs:PutLogEvents"]
    resources = ["${aws_cloudwatch_log_group.by_pnu_shadow_read.arn}:*"]
  }
}

resource "aws_iam_role_policy" "by_pnu_shadow_read" {
  name   = "read"
  role   = aws_iam_role.by_pnu_shadow_read.id
  policy = data.aws_iam_policy_document.by_pnu_shadow_read.json
}

data "archive_file" "by_pnu_shadow_read" {
  type        = "zip"
  output_path = "${path.module}/.build/by-pnu-shadow-read.zip"
  source {
    filename = "read.py"
    content  = file("${path.module}/by-pnu-shadow/read.py")
  }
}

resource "aws_lambda_function" "by_pnu_shadow_read" {
  function_name    = local.shadow_reader
  description      = "Answers a by-PNU document from the shadow table as the parcel gateway answers it from a pack (root ADR-0651)."
  role             = aws_iam_role.by_pnu_shadow_read.arn
  runtime          = local.shadow.runtime
  architectures    = ["arm64"]
  handler          = "read.handler"
  filename         = data.archive_file.by_pnu_shadow_read.output_path
  source_code_hash = data.archive_file.by_pnu_shadow_read.output_base64sha256
  timeout          = 5
  memory_size      = local.shadow.memory_mb
  environment {
    variables = {
      TABLE         = aws_dynamodb_table.by_pnu_shadow.name
      KINDS         = jsonencode(local.shadow_kinds)
      PNU_PATTERN   = local.parcel_gateway.object_key.pnu_pattern
      CONTENT_TYPE  = local.parcel_gateway.content_type
      CACHE_CONTROL = local.parcel_gateway.cache_control
    }
  }
  logging_config {
    log_format = "Text"
    log_group  = aws_cloudwatch_log_group.by_pnu_shadow_read.name
  }
  depends_on = [aws_iam_role_policy.by_pnu_shadow_read]
}

# What API Gateway assumes to invoke the reader: the integration's credentials, in place of a resource policy.
# No aws:SourceAccount condition: API Gateway's assume for an integration's credentials did not pass it (2026-12-15:
# every read answered 500, the reader was never invoked, and the role's policy allowed the invoke). Only a caller
# that may pass this role (iam:PassRole, this account's apply role) can name it as an integration's credentials.
# A trust is set only when its role is made (infra/aws-ci apply.tf, NeverATrustOrAnAssume), so the role that had the
# condition (…-by-pnu-shadow-invoke) is replaced by a new one, not changed.
data "aws_iam_policy_document" "apigateway_assume" {
  statement {
    actions = ["sts:AssumeRole"]
    principals {
      type        = "Service"
      identifiers = ["apigateway.amazonaws.com"]
    }
  }
}

resource "aws_iam_role" "by_pnu_shadow_invoke" {
  name                 = "${local.project}-by-pnu-shadow-gateway"
  assume_role_policy   = data.aws_iam_policy_document.apigateway_assume.json
  permissions_boundary = local.workload_boundary
}

data "aws_iam_policy_document" "by_pnu_shadow_invoke" {
  statement {
    sid       = "InvokeTheShadowReader"
    actions   = ["lambda:InvokeFunction"]
    resources = [aws_lambda_function.by_pnu_shadow_read.arn]
  }
}

resource "aws_iam_role_policy" "by_pnu_shadow_invoke" {
  name   = "invoke"
  role   = aws_iam_role.by_pnu_shadow_invoke.id
  policy = data.aws_iam_policy_document.by_pnu_shadow_invoke.json
}

resource "aws_apigatewayv2_api" "by_pnu_shadow" {
  name          = "${local.project}-by-pnu-shadow"
  description   = "The shadow read path of root ADR-0651: GET /parcels/<kind>/by-pnu/<pnu>, as the parcel gateway's path."
  protocol_type = "HTTP"
}

resource "aws_apigatewayv2_integration" "by_pnu_shadow" {
  api_id                 = aws_apigatewayv2_api.by_pnu_shadow.id
  integration_type       = "AWS_PROXY"
  integration_uri        = aws_lambda_function.by_pnu_shadow_read.arn
  credentials_arn        = aws_iam_role.by_pnu_shadow_invoke.arn
  payload_format_version = "2.0"
  timeout_milliseconds   = 5000
}

resource "aws_apigatewayv2_route" "by_pnu_shadow" {
  api_id    = aws_apigatewayv2_api.by_pnu_shadow.id
  route_key = "GET /parcels/{kind}/by-pnu/{pnu}"
  target    = "integrations/${aws_apigatewayv2_integration.by_pnu_shadow.id}"
}

# The stage's throttle bounds what a stranger who finds the address can spend (a shadow serves public documents).
resource "aws_apigatewayv2_stage" "by_pnu_shadow" {
  api_id      = aws_apigatewayv2_api.by_pnu_shadow.id
  name        = "$default"
  auto_deploy = true
  default_route_settings {
    throttling_rate_limit  = local.shadow.throttle.rate
    throttling_burst_limit = local.shadow.throttle.burst
  }
}

output "by_pnu_shadow_endpoint" {
  description = "The shadow read path's base address, which the load test's shadow scenarios take as their shadow_url argument."
  value       = aws_apigatewayv2_api.by_pnu_shadow.api_endpoint
}
