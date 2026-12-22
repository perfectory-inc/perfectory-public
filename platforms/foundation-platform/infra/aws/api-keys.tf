# The partners' way in (config/api-keys.contract.json, the one key ledger): an API Gateway REST API that holds a partner's
# key to its tier's usage plan (rate, burst, monthly quota) and passes the request to the API edge (contract
# api_edge.hostname), which checks the key by its SHA-256 and the operation's scopes. It adds the key's own API Gateway
# id, which no partner is told, so the edge refuses a key sent to it straight, past the quota. AWS makes each key's
# value; this stack puts its SHA-256 and id under the ledger's ssm_path, where the edge stack reads them
# (infra/identity-edge api-edge.tf). REST, not HTTP API: an HTTP API has no keys or usage plans. No cache, no logs, no
# custom domain: nothing is billed but requests.

locals {
  api_keys = jsondecode(file("${path.module}/../../config/api-keys.contract.json"))
}

resource "aws_api_gateway_rest_api" "keys" {
  name           = "${local.project}-keys"
  description    = "The partners' way in: each key's usage plan, then the API edge (config/api-keys.contract.json)."
  api_key_source = "HEADER"
  endpoint_configuration {
    types = ["REGIONAL"]
  }
}

resource "aws_api_gateway_resource" "keys_proxy" {
  rest_api_id = aws_api_gateway_rest_api.keys.id
  parent_id   = aws_api_gateway_rest_api.keys.root_resource_id
  path_part   = "{proxy+}"
}

resource "aws_api_gateway_method" "keys_proxy" {
  rest_api_id      = aws_api_gateway_rest_api.keys.id
  resource_id      = aws_api_gateway_resource.keys_proxy.id
  http_method      = "ANY"
  authorization    = "NONE"
  api_key_required = true
  request_parameters = {
    "method.request.path.proxy"                      = true
    "method.request.header.${local.api_keys.header}" = true
  }
}

# The edge reads the key itself: its header goes on, named, with the path and query as they came.
resource "aws_api_gateway_integration" "keys_proxy" {
  rest_api_id             = aws_api_gateway_rest_api.keys.id
  resource_id             = aws_api_gateway_resource.keys_proxy.id
  http_method             = aws_api_gateway_method.keys_proxy.http_method
  type                    = "HTTP_PROXY"
  integration_http_method = "ANY"
  uri                     = "https://${local.contract.api_edge.hostname}/{proxy}"
  request_parameters = {
    "integration.request.path.proxy"                      = "method.request.path.proxy"
    "integration.request.header.${local.api_keys.header}" = "method.request.header.${local.api_keys.header}"
    # Set here, so a caller's own is overwritten.
    "integration.request.header.${local.api_keys.id_header}" = "context.identity.apiKeyId"
  }
}

resource "aws_api_gateway_deployment" "keys" {
  rest_api_id = aws_api_gateway_rest_api.keys.id
  triggers = {
    redeployment = sha1(jsonencode([aws_api_gateway_resource.keys_proxy, aws_api_gateway_method.keys_proxy, aws_api_gateway_integration.keys_proxy]))
  }
  lifecycle {
    create_before_destroy = true
  }
}

resource "aws_api_gateway_stage" "keys" {
  rest_api_id   = aws_api_gateway_rest_api.keys.id
  deployment_id = aws_api_gateway_deployment.keys.id
  stage_name    = "live"
}

resource "aws_api_gateway_usage_plan" "keys" {
  for_each    = local.api_keys.tiers
  name        = "${local.project}-${each.key}"
  description = each.value.reason
  api_stages {
    api_id = aws_api_gateway_rest_api.keys.id
    stage  = aws_api_gateway_stage.keys.stage_name
  }
  throttle_settings {
    rate_limit  = each.value.rate_per_second
    burst_limit = each.value.burst
  }
  quota_settings {
    limit  = each.value.quota_per_month
    period = "MONTH"
  }
}

# A revoked key stays, disabled. The state keeps its value: the provider has no write-only field for it; move it to one when it has (contract secrets.in_state).
resource "aws_api_gateway_api_key" "keys" {
  for_each    = local.api_keys.keys
  name        = "${local.project}-${each.key}"
  description = each.value.reason
  enabled     = each.value.status == "active"
}

resource "aws_api_gateway_usage_plan_key" "keys" {
  for_each      = local.api_keys.keys
  key_id        = aws_api_gateway_api_key.keys[each.key].id
  key_type      = "API_KEY"
  usage_plan_id = aws_api_gateway_usage_plan.keys[each.value.tier].id
}

# What the edge holds a presented key to: its SHA-256, never its value, and the id API Gateway adds.
resource "aws_ssm_parameter" "api_key_hashes" {
  for_each = local.api_keys.keys
  name     = "${local.api_keys.ssm_path}${each.key}"
  type     = "String"
  value    = jsonencode({ sha256 = sha256(aws_api_gateway_api_key.keys[each.key].value), gateway_key = aws_api_gateway_api_key.keys[each.key].id })
}

output "api_keys_endpoint" {
  description = "The partners' base address: a partner calls <this>/v1/... with its key in the ledger's header."
  value       = aws_api_gateway_stage.keys.invoke_url
}
