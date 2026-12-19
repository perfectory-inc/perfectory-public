# The API platform's public edge (root ADR-0655 decision 6; contract api_edge): one Worker on its hostname, its route
# table built here from the OpenAPI documents of the services it fronts, the Access service token those services'
# hostnames admit (the policy api-edge, on each service's Access application), and a per-visitor rate limit. The code is
# api-edge.mjs (its test api-edge.test.mjs, run by orchestration/tests/test_api_edge_worker.py). The edge apply token
# holds Workers Scripts Edit and, on the zone, Workers Routes Edit for this.

locals {
  api_edge = local.platform.api_edge
  # The one key ledger (config/api-keys.contract.json, root ADR-0655 decision 6).
  api_ledger = jsondecode(file("${path.module}/../../config/api-keys.contract.json"))
  # Every operation of every fronted document: its service's hostname, its path as an anchored pattern (a {parameter}
  # is one segment), its methods, and the scopes a method asks of a key (its security requirements under the
  # ledger's scheme, the document's own when the operation names none, as OpenAPI reads it; a method without one is
  # open to every caller, as before the ledger).
  api_edge_documents = { for service, document in local.api_edge.apis : service => jsondecode(file("${path.module}/../../${document}")) }
  api_edge_routes = flatten([for service, document in local.api_edge_documents : [
    for route, operations in document.paths : {
      origin  = local.platform[service].hostname
      pattern = "^${replace(route, "/\\{[^/}]+\\}/", "[^/]+")}$"
      methods = sort([for method in keys(operations) : upper(method) if contains(["get", "put", "post", "delete", "patch"], method)])
      scopes = { for method, operation in operations : upper(method) => distinct(flatten([
        for requirement in try(operation.security, try(document.security, [])) : try(requirement[local.api_ledger.security_scheme], [])
      ])) if contains(["get", "put", "post", "delete", "patch"], method) && anytrue([for requirement in try(operation.security, try(document.security, [])) : contains(keys(requirement), local.api_ledger.security_scheme)]) }
    }
  ]])
  # A secret key by its SHA-256 (infra/aws api-keys.tf puts one parameter a key, named by its ledger id), while the
  # ledger holds it active; a public key by its value, with its origins.
  api_secret_keys = { for index, name in data.aws_ssm_parameters_by_path.api_key_hashes.names :
    data.aws_ssm_parameters_by_path.api_key_hashes.values[index] => {
      id        = basename(name)
      scopes    = local.api_ledger.keys[basename(name)].scopes
      recipient = try(local.api_ledger.keys[basename(name)].recipient, null)
    } if try(local.api_ledger.keys[basename(name)].status, "") == "active"
  }
  api_public_keys = { for id, key in local.api_ledger.keys : key.value => { id = id, scopes = key.scopes, origins = key.origins }
  if key.kind == "public" && key.status == "active" }
}

# None before infra/aws has made a key: an empty path is an empty list, so this plans before that apply.
data "aws_ssm_parameters_by_path" "api_key_hashes" {
  path = trimsuffix(local.api_ledger.ssm_path, "/")
}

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
}

resource "cloudflare_workers_script" "api_edge" {
  account_id         = var.account_id
  script_name        = local.api_edge.worker
  content            = file("${path.module}/api-edge.mjs")
  main_module        = "api-edge.mjs"
  compatibility_date = local.api_edge.compatibility_date
  bindings = [
    { type = "json", name = "ROUTES", json = jsonencode(local.api_edge_routes) },
    { type = "json", name = "SECRET_KEYS", json = jsonencode(local.api_secret_keys) },
    { type = "json", name = "PUBLIC_KEYS", json = jsonencode(local.api_public_keys) },
    { type = "secret_text", name = "ACCESS_CLIENT_ID", text = cloudflare_zero_trust_access_service_token.api_edge.client_id },
    { type = "secret_text", name = "ACCESS_CLIENT_SECRET", text = cloudflare_zero_trust_access_service_token.api_edge.client_secret },
    {
      type         = "ratelimit"
      name         = "VISITOR_RATE_LIMIT"
      namespace_id = local.api_edge.rate_limit.namespace_id
      simple       = { limit = local.api_edge.rate_limit.limit, period = local.api_edge.rate_limit.period }
    },
  ]
  observability = { enabled = true }
}

resource "cloudflare_workers_custom_domain" "api_edge" {
  account_id = var.account_id
  zone_id    = data.cloudflare_zone.issuer.zone_id
  hostname   = local.api_edge.hostname
  service    = cloudflare_workers_script.api_edge.script_name
  # The services admit the Worker before its name serves anything.
  depends_on = [
    cloudflare_zero_trust_access_application.listing_api,
    cloudflare_zero_trust_access_application.data_api,
    cloudflare_zero_trust_access_application.member_api,
  ]
}
