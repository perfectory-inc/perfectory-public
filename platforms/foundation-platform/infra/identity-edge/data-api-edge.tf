# The domain-1 data API's edge (contract data_api): its tunnel, the tunnel's routes to foundation-data-api on
# the task's loopback, the token in the task's secret, and its hostname behind Access. The data API task
# (infra/aws data-api.tf) runs the connector, as the identity task runs its own.
#
# Staff reach the hostname (the console's Access policy, console-edge.tf) and so does the API edge Worker (api-edge.tf,
# its Access service token): the public asks the edge (api.perfectory.io), as for the listing API; the key check joins
# that Worker (config/api-keys.contract.json).

locals {
  data_api        = local.platform.data_api
  data_api_origin = "http://127.0.0.1:${jsondecode(file("${path.module}/../../services/foundation-data-api/service.json")).port}"
  # The routes are the OpenAPI document's (one definition, generated from the service): each
  # path's first segment after /v1/ (places covers /v1/places/{place_id} and /v1/places:lookup). Every other path is 404.
  data_api_routes = distinct([for path in keys(jsondecode(file("${path.module}/../../generated/openapi/data.v1.json")).paths) : regex("^/v1/([a-z-]+)", path)[0]])
  data_api_path   = "^/v1/(${join("|", local.data_api_routes)})([/:].*)?$"
}

resource "cloudflare_zero_trust_tunnel_cloudflared" "data_api" {
  account_id = var.account_id
  name       = local.data_api.tunnel
  config_src = "cloudflare"
}

resource "cloudflare_zero_trust_tunnel_cloudflared_config" "data_api" {
  account_id = var.account_id
  tunnel_id  = cloudflare_zero_trust_tunnel_cloudflared.data_api.id
  config = {
    ingress = [
      {
        hostname = local.data_api.hostname
        path     = local.data_api_path
        service  = local.data_api_origin
        origin_request = {
          access = { required = true, team_name = local.access_team, aud_tag = [cloudflare_zero_trust_access_application.data_api.aud] }
        }
      },
      { service = "http_status:404" },
    ]
  }
}

resource "cloudflare_zero_trust_access_application" "data_api" {
  account_id                = var.account_id
  name                      = local.data_api.tunnel
  type                      = "self_hosted"
  domain                    = local.data_api.hostname
  destinations              = [{ type = "public", uri = local.data_api.hostname }]
  session_duration          = "24h"
  allowed_idps              = [cloudflare_zero_trust_access_identity_provider.console_zitadel.id]
  auto_redirect_to_identity = true
  app_launcher_visible      = false
  policies = [
    { id = cloudflare_zero_trust_access_policy.console.id, precedence = 1 },
    { id = cloudflare_zero_trust_access_policy.api_edge.id, precedence = 2 },
  ]
}

# Only once Access guards the hostname does the name resolve to the tunnel.
resource "cloudflare_dns_record" "data_api" {
  zone_id    = data.cloudflare_zone.issuer.zone_id
  name       = local.data_api.hostname
  type       = "CNAME"
  content    = "${cloudflare_zero_trust_tunnel_cloudflared.data_api.id}.cfargotunnel.com"
  proxied    = true
  ttl        = 1
  comment    = "Data API tunnel"
  depends_on = [cloudflare_zero_trust_access_application.data_api]
}

# The state keeps its token: the Cloudflare provider has no write-only field for it; move it to one when it has (contract secrets.in_state).
data "cloudflare_zero_trust_tunnel_cloudflared_token" "data_api" {
  account_id = var.account_id
  tunnel_id  = cloudflare_zero_trust_tunnel_cloudflared.data_api.id
}

# This stack owns the secret and its value, write-only, as the identity tunnel's (main.tf).
resource "aws_secretsmanager_secret" "data_api_tunnel" {
  name        = local.data_api.tunnel_secret
  description = "The data API task's Cloudflare tunnel token (${local.data_api.hostname}); written by infra/identity-edge only."
}

resource "aws_secretsmanager_secret_version" "data_api_tunnel" {
  secret_id                = aws_secretsmanager_secret.data_api_tunnel.id
  secret_string_wo         = data.cloudflare_zero_trust_tunnel_cloudflared_token.data_api.token
  secret_string_wo_version = 1
}
