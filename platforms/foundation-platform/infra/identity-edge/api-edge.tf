# The API platform's public edge (contract api_edge): one Worker on its hostname, its route
# table built here from the OpenAPI documents of the services it fronts, the Access service token those services'
# hostnames admit (the policy api-edge, on each service's Access application), and a per-visitor rate limit. The code is
# api-edge.mjs (its test api-edge.test.mjs, run by orchestration/tests/test_api_edge_worker.py). The edge apply token
# holds Workers Scripts Edit and, on the zone, Workers Routes Edit for this.

locals {
  api_edge = local.platform.api_edge
  # Every operation of every fronted document: its service's hostname, its path as an anchored pattern (a {parameter}
  # is one segment), its methods, and the scopes a method asks of a key (its security under the ledger's scheme; a
  # method without one is as open as its document says). An operation without its own security takes its document's.
  api_edge_routes = flatten([for service, document in local.api_edge.apis : [
    for route, operations in jsondecode(file("${path.module}/../../${document}")).paths : {
      origin  = local.platform[service].hostname
      pattern = "^${replace(route, "/\\{[^/}]+\\}/", "[^/]+")}$"
      methods = sort([for method in keys(operations) : upper(method) if contains(["get", "put", "post", "delete", "patch"], method)])
      scopes = { for method, scopes in {
        for method, operation in operations : method => [
          for requirement in try(operation.security, jsondecode(file("${path.module}/../../${document}")).security, []) :
          requirement[local.api_ledger.security_scheme] if contains(keys(requirement), local.api_ledger.security_scheme)
        ] if contains(["get", "put", "post", "delete", "patch"], method)
      } : upper(method) => distinct(flatten(scopes)) if length(scopes) > 0 }
    }
  ]])
  # The key ledger's active keys by their SHA-256. infra/aws api-keys.tf puts one parameter a key, named by its ledger
  # id: the hash and the key's API Gateway id, never the value.
  api_ledger = jsondecode(file("${path.module}/../../config/api-keys.contract.json"))
  api_edge_keys = { for id, parameter in data.aws_ssm_parameter.api_keys :
    jsondecode(nonsensitive(parameter.value)).sha256 => {
      id          = id
      gateway_key = jsondecode(nonsensitive(parameter.value)).gateway_key
      scopes      = local.api_ledger.keys[id].scopes
      recipient   = try(local.api_ledger.keys[id].recipient, null)
    }
  }
  # The table goes into the module, not a binding: a JSON binding holds at most 5 KB (Workers limits, environment
  # variable size; Cloudflare 10054 at 6.7 kB, cloudflare-apply 50759153608, 2026-12-21), the script 64 MiB.
  # The upload is one module: the shared rule of whose request it is goes in where the module imports it (login-edge.mjs
  # too, main.tf).
  visitor_import      = "import { visitorAddress, visitorKey } from \"../../services/edge-worker/visitor-address.mjs\";"
  visitor_source      = file("${path.module}/../../services/edge-worker/visitor-address.mjs")
  api_edge_source     = replace(file("${path.module}/api-edge.mjs"), local.visitor_import, local.visitor_source)
  api_edge_routes_tag = "const ROUTES = [];"
  api_edge_keys_tag   = "const KEYS = {};"
  # The Seoul front (config/cdn-front-door.contract.json doors.api): CloudFront answers the public hostname and asks
  # the Worker on the door's origin hostname, its one custom domain.
  api_edge_front  = jsondecode(file("${path.module}/../../config/cdn-front-door.contract.json"))
  api_edge_door   = local.api_edge_front.doors.api
  api_edge_domain = local.api_edge_door.origin_hostname
  api_edge_viewer = jsondecode(file("${path.module}/../../config/r2-connections.contract.json")).visitor_rate_limit
}

# Each by its name: no CI role reads parameters by path (infra/aws-ci-root ai-node.tf NoParametersByPath).
data "aws_ssm_parameter" "api_keys" {
  for_each = { for id, key in local.api_ledger.keys : id => key if key.status == "active" }
  name     = "${local.api_ledger.ssm_path}${each.key}"
}

# Our load test's token (contract checks.load.load_tokens api_edge, collect.minted_source_secrets minted_by): made here,
# written to its slot write-only for the load task, which alone reads it, and bound to the Worker, which does not count
# a request that carries it.
locals {
  api_load_slot   = one([for name, entry in local.platform.collect.minted_source_secrets : name if entry.gateway == "api_edge"])
  api_load_header = jsondecode(file("${path.module}/../../config/r2-connections.contract.json")).visitor_rate_limit.load_token_header

  # The browser apps that read the edge (the Gongzzang web reads the public list from the browser).
  api_browser_origins = join(",", jsondecode(file("${path.module}/../../config/r2-connections.contract.json")).browser_origins.origins)
}

# The state keeps its result, which the Worker's binding below takes: the random provider has no write-only field for it; move it to one when it has (contract secrets.in_state).
resource "random_password" "api_load_token" {
  length  = local.platform.collect.minted_source_secrets[local.api_load_slot].length
  special = false
}

data "aws_secretsmanager_secret" "api_load_token" {
  name = "${local.platform.tags.project}/source/${local.platform.collect.source_secrets[local.api_load_slot]}"
}

resource "aws_secretsmanager_secret_version" "api_load_token" {
  secret_id                = data.aws_secretsmanager_secret.api_load_token.arn
  secret_string_wo         = random_password.api_load_token.result
  secret_string_wo_version = 1
}

# The state keeps its client_secret: the Cloudflare provider has no write-only field for it; move it to one when it has (contract secrets.in_state).
resource "cloudflare_zero_trust_access_service_token" "api_edge" {
  account_id = var.account_id
  name       = local.api_edge.worker
  duration   = "forever"
}

resource "cloudflare_zero_trust_access_policy" "api_edge" {
  account_id = var.account_id
  name       = local.api_edge.worker
  decision   = "non_identity"
  include    = [{ service_token = { token_id = cloudflare_zero_trust_access_service_token.api_edge.id } }]
  # Cloudflare refuses to delete a policy an application holds: the application lets go first.
  lifecycle { create_before_destroy = true }
}

# The state keeps its secret_text bindings: the Cloudflare provider has no write-only field for it; move it to one when it has (contract secrets.in_state).
resource "cloudflare_workers_script" "api_edge" {
  account_id  = var.account_id
  script_name = local.api_edge.worker
  content = replace(replace(local.api_edge_source,
    local.api_edge_routes_tag, "const ROUTES = ${jsonencode(local.api_edge_routes)};"),
  local.api_edge_keys_tag, "const KEYS = ${jsonencode(local.api_edge_keys)};")
  main_module        = "api-edge.mjs"
  compatibility_date = local.api_edge.compatibility_date
  bindings = [
    { type = "secret_text", name = "ACCESS_CLIENT_ID", text = cloudflare_zero_trust_access_service_token.api_edge.client_id },
    { type = "secret_text", name = "ACCESS_CLIENT_SECRET", text = cloudflare_zero_trust_access_service_token.api_edge.client_secret },
    { type = "secret_text", name = local.api_edge.load_token_binding, text = random_password.api_load_token.result },
    { type = "plain_text", name = "LOAD_TOKEN_HEADER", text = local.api_load_header },
    { type = "plain_text", name = "ALLOWED_ORIGINS", text = local.api_browser_origins },
    { type = "plain_text", name = "VIEWER_ADDRESS_HEADER", text = local.api_edge_viewer.viewer_address_header },
    { type = "plain_text", name = "VIEWER_ADDRESS_ASN", text = tostring(local.api_edge_viewer.viewer_address_asn) },
    { type = "plain_text", name = "VIEWER_IPV6_PREFIX_BITS", text = tostring(local.api_edge_viewer.ipv6_prefix_bits) },
    { type = "plain_text", name = "SERVER_ADDRESS", text = local.platform.network.egress.address },
    { type = "plain_text", name = "RETRY_AFTER_SECONDS", text = tostring(local.api_edge.rate_limit.period) },
    {
      type         = "ratelimit"
      name         = "VISITOR_RATE_LIMIT"
      namespace_id = local.api_edge.rate_limit.namespace_id
      simple       = { limit = local.api_edge.rate_limit.limit, period = local.api_edge.rate_limit.period }
    },
  ]
  observability = { enabled = true }
  lifecycle {
    precondition {
      condition     = alltrue([for tag in [local.api_edge_routes_tag, local.api_edge_keys_tag] : length(split(tag, local.api_edge_source)) == 2])
      error_message = "api-edge.mjs declares its route table and its keys exactly once each, as `const ROUTES = [];` and `const KEYS = {};`, which the upload replaces."
    }
  }
}

resource "cloudflare_workers_custom_domain" "api_edge" {
  account_id = var.account_id
  zone_id    = data.cloudflare_zone.issuer.zone_id
  hostname   = local.api_edge_domain
  service    = cloudflare_workers_script.api_edge.script_name
  # The services admit the Worker before its name serves anything.
  depends_on = [
    cloudflare_zero_trust_access_application.listing_api,
    cloudflare_zero_trust_access_application.data_api,
    cloudflare_zero_trust_access_application.member_api,
  ]
  lifecycle {
    precondition {
      condition     = local.api_edge_front.fronts[local.api_edge_door.front].public_hostname == local.api_edge.hostname
      error_message = "The api door's front answers the API edge's hostname (config/aws-platform.contract.json api_edge)."
    }
  }
}
