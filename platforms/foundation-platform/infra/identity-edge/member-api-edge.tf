# The domain-3 member API's edge (contract member_api): its tunnel, the tunnel's routes to
# foundation-member-api on the task's loopback, the token in the task's secret, and its hostname behind Access, as the
# data API's (data-api-edge.tf). The member task (infra/aws member-api.tf) runs the connector.
#
# Access admits staff (the console's policy), the API edge Worker (api-edge.tf, its service token) and the listing service
# (listing-api-edge.tf, its own service token, server to server): the public reach
# the hostname only through the Worker, on the routes the OpenAPI document declares, which forwards a member's sign-in
# token and never keeps an answer to one. Each route's security in that document says who may ask it, `{}` anyone.

locals {
  member_api        = local.platform.member_api
  member_api_origin = "http://127.0.0.1:${local.member_api.service.api_port}"
  # The routes are the OpenAPI document's (one definition, generated from the service): each path's
  # first segment after /v1/. Every other path is 404.
  # businesses: a listing task of the release before asks it here until its own rollout; the next release takes it out.
  member_api_routes = distinct(concat(["businesses"], [for path in keys(jsondecode(file("${path.module}/../../generated/openapi/member.v1.json")).paths) : regex("^/v1/([a-z-]+)", path)[0]]))
  member_api_path   = "^/v1/(${join("|", local.member_api_routes)})([/:].*)?$"
}

resource "cloudflare_zero_trust_tunnel_cloudflared" "member_api" {
  account_id = var.account_id
  name       = local.member_api.tunnel
  config_src = "cloudflare"
}

resource "cloudflare_zero_trust_tunnel_cloudflared_config" "member_api" {
  account_id = var.account_id
  tunnel_id  = cloudflare_zero_trust_tunnel_cloudflared.member_api.id
  config = {
    ingress = [
      {
        hostname = local.member_api.hostname
        path     = local.member_api_path
        service  = local.member_api_origin
        origin_request = {
          access = { required = true, team_name = local.access_team, aud_tag = [cloudflare_zero_trust_access_application.member_api.aud] }
        }
      },
      { service = "http_status:404" },
    ]
  }
}

resource "cloudflare_zero_trust_access_application" "member_api" {
  account_id                = var.account_id
  name                      = local.member_api.tunnel
  type                      = "self_hosted"
  domain                    = local.member_api.hostname
  destinations              = [{ type = "public", uri = local.member_api.hostname }]
  session_duration          = "24h"
  allowed_idps              = [cloudflare_zero_trust_access_identity_provider.console_zitadel.id]
  auto_redirect_to_identity = true
  app_launcher_visible      = false
  policies = [
    { id = cloudflare_zero_trust_access_policy.console.id, precedence = 1 },
    { id = cloudflare_zero_trust_access_policy.api_edge.id, precedence = 2 },
    { id = cloudflare_zero_trust_access_policy.listing_api_members.id, precedence = 3 },
  ]
}

# Only once Access guards the hostname does the name resolve to the tunnel.
resource "cloudflare_dns_record" "member_api" {
  zone_id    = data.cloudflare_zone.issuer.zone_id
  name       = local.member_api.hostname
  type       = "CNAME"
  content    = "${cloudflare_zero_trust_tunnel_cloudflared.member_api.id}.cfargotunnel.com"
  proxied    = true
  ttl        = 1
  comment    = "Member API tunnel"
  depends_on = [cloudflare_zero_trust_access_application.member_api]
}

# The state keeps its token: the Cloudflare provider has no write-only field for it; move it to one when it has (contract secrets.in_state).
data "cloudflare_zero_trust_tunnel_cloudflared_token" "member_api" {
  account_id = var.account_id
  tunnel_id  = cloudflare_zero_trust_tunnel_cloudflared.member_api.id
}

# This stack owns the secret and its value, write-only, as the data API tunnel's.
resource "aws_secretsmanager_secret" "member_api_tunnel" {
  name        = local.member_api.tunnel_secret
  description = "The member API task's Cloudflare tunnel token (${local.member_api.hostname}); written by infra/identity-edge only."
}

resource "aws_secretsmanager_secret_version" "member_api_tunnel" {
  secret_id                = aws_secretsmanager_secret.member_api_tunnel.id
  secret_string_wo         = data.cloudflare_zero_trust_tunnel_cloudflared_token.member_api.token
  secret_string_wo_version = 1
}
