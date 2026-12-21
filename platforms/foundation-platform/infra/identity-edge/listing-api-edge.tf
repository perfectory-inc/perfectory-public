# The domain-2 listing API's edge (contract listing_api): its tunnel, the tunnel's routes to
# foundation-listing-api on the task's loopback, the token in the task's secret, and its hostname behind Access, as the
# data API's (data-api-edge.tf). The listing task (infra/aws listing-api.tf) runs the connector.
#
# Access admits staff (the console's policy) and the API edge Worker (api-edge.tf, its service token): the public reach
# the hostname only through the Worker, on the routes the OpenAPI document declares.

locals {
  listing_api        = local.platform.listing_api
  listing_api_origin = "http://127.0.0.1:${local.listing_api.service.api_port}"
  # The routes are the OpenAPI document's (one definition, generated from the service): each path's
  # first segment after /v1/. Every other path is 404.
  listing_api_routes = distinct([for path in keys(jsondecode(file("${path.module}/../../generated/openapi/listing.v1.json")).paths) : regex("^/v1/([a-z-]+)", path)[0]])
  listing_api_path   = "^/v1/(${join("|", local.listing_api_routes)})([/:].*)?$"
}

resource "cloudflare_zero_trust_tunnel_cloudflared" "listing_api" {
  account_id = var.account_id
  name       = local.listing_api.tunnel
  config_src = "cloudflare"
}

resource "cloudflare_zero_trust_tunnel_cloudflared_config" "listing_api" {
  account_id = var.account_id
  tunnel_id  = cloudflare_zero_trust_tunnel_cloudflared.listing_api.id
  config = {
    ingress = [
      { hostname = local.listing_api.hostname, path = local.listing_api_path, service = local.listing_api_origin },
      { service = "http_status:404" },
    ]
  }
}

resource "cloudflare_zero_trust_access_application" "listing_api" {
  account_id                = var.account_id
  name                      = local.listing_api.tunnel
  type                      = "self_hosted"
  domain                    = local.listing_api.hostname
  destinations              = [{ type = "public", uri = local.listing_api.hostname }]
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
resource "cloudflare_dns_record" "listing_api" {
  zone_id    = data.cloudflare_zone.issuer.zone_id
  name       = local.listing_api.hostname
  type       = "CNAME"
  content    = "${cloudflare_zero_trust_tunnel_cloudflared.listing_api.id}.cfargotunnel.com"
  proxied    = true
  ttl        = 1
  comment    = "Listing API tunnel"
  depends_on = [cloudflare_zero_trust_access_application.listing_api]
}

# The state keeps its token: the Cloudflare provider has no write-only field for it; move it to one when it has (contract secrets.in_state).
data "cloudflare_zero_trust_tunnel_cloudflared_token" "listing_api" {
  account_id = var.account_id
  tunnel_id  = cloudflare_zero_trust_tunnel_cloudflared.listing_api.id
}

# This stack owns the secret and its value, write-only, as the data API tunnel's.
resource "aws_secretsmanager_secret" "listing_api_tunnel" {
  name        = local.listing_api.tunnel_secret
  description = "The listing API task's Cloudflare tunnel token (${local.listing_api.hostname}); written by infra/identity-edge only."
}

resource "aws_secretsmanager_secret_version" "listing_api_tunnel" {
  secret_id                = aws_secretsmanager_secret.listing_api_tunnel.id
  secret_string_wo         = data.cloudflare_zero_trust_tunnel_cloudflared_token.listing_api.token
  secret_string_wo_version = 1
}

# The listing service asks the member service, server to server, who a caller is and which office they hold a place in
# (foundation-listing-api write.rs Members): its own Access service token, which the member hostname
# admits (member-api-edge.tf), and the token's pair in a secret the listing task reads (contract
# listing_api.member_access_secret). This stack owns the secret and its value, write-only, as the tunnel's.
# The state keeps its client_secret: the Cloudflare provider has no write-only field for it; move it to one when it has (contract secrets.in_state).
resource "cloudflare_zero_trust_access_service_token" "listing_api_members" {
  account_id = var.account_id
  name       = "${local.listing_api.tunnel}-members"
  duration   = "forever"
}

resource "cloudflare_zero_trust_access_policy" "listing_api_members" {
  account_id = var.account_id
  name       = "${local.listing_api.tunnel}-members"
  decision   = "non_identity"
  include    = [{ service_token = { token_id = cloudflare_zero_trust_access_service_token.listing_api_members.id } }]
}

resource "aws_secretsmanager_secret" "listing_api_member_access" {
  name        = local.listing_api.member_access_secret
  description = "The listing API's Access service token to the member API (${local.member_api.hostname}); written by infra/identity-edge only."
}

resource "aws_secretsmanager_secret_version" "listing_api_member_access" {
  secret_id = aws_secretsmanager_secret.listing_api_member_access.id
  secret_string_wo = jsonencode({
    client_id     = cloudflare_zero_trust_access_service_token.listing_api_members.client_id
    client_secret = cloudflare_zero_trust_access_service_token.listing_api_members.client_secret
  })
  secret_string_wo_version = 1
}

# The listing task's tunnel token and its Access service token in one secret (contract listing_api.edge_secret): this
# stack writes both and the listing task's execution role alone reads both (contract secrets.rule). The two secrets above
# go once the task reads this one. The values are the Cloudflare resources' own, as above: nothing new is made.
resource "aws_secretsmanager_secret" "listing_api_edge" {
  name        = local.listing_api.edge_secret
  description = "The listing API task's tunnel token and its Access service token to the member API (${local.member_api.hostname}); written by infra/identity-edge only."
}

resource "aws_secretsmanager_secret_version" "listing_api_edge" {
  secret_id = aws_secretsmanager_secret.listing_api_edge.id
  secret_string_wo = jsonencode({
    tunnel_token  = data.cloudflare_zero_trust_tunnel_cloudflared_token.listing_api.token
    client_id     = cloudflare_zero_trust_access_service_token.listing_api_members.client_id
    client_secret = cloudflare_zero_trust_access_service_token.listing_api_members.client_secret
  })
  secret_string_wo_version = 1
}
