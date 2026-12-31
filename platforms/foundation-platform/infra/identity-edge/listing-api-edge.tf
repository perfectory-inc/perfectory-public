# The domain-2 listing API's old way in (contract listing_api): its tunnel, the tunnel's routes to foundation-listing-api
# and its hostname behind Access. The load balancer took its place and no task runs the connector: Cloudflare deletes a
# tunnel only once its last connector is gone, so all this goes in the next deployment.
#
# Access admits staff (the console's policy) and the API edge Worker (api-edge.tf, its service token): the public reach
# the hostname only through the Worker, on the routes the OpenAPI document declares.

locals {
  listing_api        = local.platform.listing_api
  listing_api_origin = "http://127.0.0.1:${jsondecode(file("${path.module}/../../services/foundation-listing-api/service.json")).port}"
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
      {
        hostname = local.listing_api.hostname
        path     = local.listing_api_path
        service  = local.listing_api_origin
        origin_request = {
          access = { required = true, team_name = local.access_team, aud_tag = [cloudflare_zero_trust_access_application.listing_api.aud] }
        }
      },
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
