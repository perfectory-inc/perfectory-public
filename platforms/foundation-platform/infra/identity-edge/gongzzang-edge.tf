# Gongzzang's edge (owner 2026-12-19, decision 8; contract gongzzang_app): its tunnel, the tunnel's route to the web on the
# task's loopback, and the token in the task's secret. The task (infra/aws gongzzang.tf) runs the connector. Until launch
# the site is the owner's to check (coordinator 2026-12-20): an Access application lets in only the staff the console's
# policy lets in, and it goes at launch (docs/scale-ledger.md S85).
#
# The hostname's record is made only once the service is to run (gongzzang_app.service.desired_count above 0), so until
# launch the zone keeps whatever answers there now and this stack does not touch it.

locals {
  gongzzang         = local.platform.gongzzang_app
  gongzzang_running = local.gongzzang.service.desired_count > 0
  # The product's public hostname, written nowhere in the platform's contract: the host of the member application's
  # first redirect URI (identity-platform config/member-applications.v1.json; infra/aws gongzzang.tf reads the same).
  gongzzang_hostname = regex("^https://([^/]+)/", one([for app in jsondecode(file("${path.module}/../../../identity-platform/config/member-applications.v1.json")).applications :
  app.redirect_uris[0] if app.name == trimsuffix(local.gongzzang.client_result, "_client_id")]))[0]
  gongzzang_labels = split(".", local.gongzzang_hostname)
  gongzzang_zone   = join(".", slice(local.gongzzang_labels, length(local.gongzzang_labels) - 2, length(local.gongzzang_labels)))
}

resource "cloudflare_zero_trust_tunnel_cloudflared" "gongzzang" {
  account_id = var.account_id
  name       = local.gongzzang.tunnel
  config_src = "cloudflare"
}

resource "cloudflare_zero_trust_tunnel_cloudflared_config" "gongzzang" {
  account_id = var.account_id
  tunnel_id  = cloudflare_zero_trust_tunnel_cloudflared.gongzzang.id
  config = {
    ingress = [
      { hostname = local.gongzzang_hostname, service = "http://127.0.0.1:${local.gongzzang.service.web_port}" },
      { service = "http_status:404" },
    ]
  }
}

data "cloudflare_zone" "gongzzang" {
  count = local.gongzzang_running ? 1 : 0
  filter = {
    name = local.gongzzang_zone
  }
}

resource "cloudflare_zero_trust_access_application" "gongzzang" {
  account_id                = var.account_id
  name                      = "gongzzang-preview"
  type                      = "self_hosted"
  domain                    = local.gongzzang_hostname
  destinations              = [{ type = "public", uri = local.gongzzang_hostname }]
  session_duration          = "24h"
  allowed_idps              = [cloudflare_zero_trust_access_identity_provider.console_zitadel.id]
  auto_redirect_to_identity = true
  app_launcher_visible      = false
  policies                  = [{ id = cloudflare_zero_trust_access_policy.console.id, precedence = 1 }]
}

# Only once Access guards the hostname does the name resolve to the tunnel.
# shortcut: held at no record while the edge apply token cannot edit the product zone's DNS (Cloudflare 10000,
# 2026-12-20); back to local.gongzzang_running once the token is made in code with that permission.
resource "cloudflare_dns_record" "gongzzang" {
  count      = 0
  zone_id    = data.cloudflare_zone.gongzzang[0].zone_id
  name       = local.gongzzang_hostname
  type       = "CNAME"
  content    = "${cloudflare_zero_trust_tunnel_cloudflared.gongzzang.id}.cfargotunnel.com"
  proxied    = true
  ttl        = 1
  comment    = "Gongzzang web tunnel (owner decision 8, 2026-12-19)"
  depends_on = [cloudflare_zero_trust_access_application.gongzzang]
}

data "cloudflare_zero_trust_tunnel_cloudflared_token" "gongzzang" {
  account_id = var.account_id
  tunnel_id  = cloudflare_zero_trust_tunnel_cloudflared.gongzzang.id
}

# This stack owns the secret and its value, write-only, as the member API tunnel's (member-api-edge.tf).
resource "aws_secretsmanager_secret" "gongzzang_tunnel" {
  name        = local.gongzzang.tunnel_secret
  description = "The Gongzzang task's Cloudflare tunnel token (${local.gongzzang_hostname}); written by infra/identity-edge only."
}

resource "aws_secretsmanager_secret_version" "gongzzang_tunnel" {
  secret_id                = aws_secretsmanager_secret.gongzzang_tunnel.id
  secret_string_wo         = data.cloudflare_zero_trust_tunnel_cloudflared_token.gongzzang.token
  secret_string_wo_version = 1
}
