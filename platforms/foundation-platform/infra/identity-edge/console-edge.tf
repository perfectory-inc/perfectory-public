# The console's edge (W130c, coordinator decision B): the Access organization, the
# console's identity provider, policy and application, its tunnel, the tunnel's route and its DNS record. The host's
# former edge apply (deleted, W142b) made them; this stack adopted them by import (cloudflare-apply 48512170205:
# 7 imported, 0 destroyed), and the import blocks are gone since. A plan that destroys or replaces the application, the
# tunnel or the record is a stop. Staff sign in at the AWS Zitadel: the one-time PIN and the host's e-mail allowlist
# are gone from the console.

locals {
  console_app    = one([for app in jsondecode(file("${path.module}/../../../identity-platform/config/staff-console-applications.v1.json")).applications : app if app.name == "dawneer"])
  console_host   = regex("^https://([^/:]+)/", local.console_app.redirect_uris[0])[0]
  console_origin = "http://127.0.0.1:${local.platform.staff.service.console_port}"
}

# Staff sign in at the AWS Zitadel (coordinator 2026-12-10, decision B, contract staff.access): the client the identity
# config task made there (its project refuses anyone without the role staff) and stored in staff.access.client_secret,
# which only the Cloudflare role reads (infra/aws-ci ReadTheAccessClient). The list of who may enter lives in Zitadel
# alone: the policy below lets in whoever this provider signs in, nothing is copied here.
data "aws_secretsmanager_secret_version" "access_client" {
  secret_id = local.platform.staff.access.client_secret
}

locals {
  access_client = jsondecode(data.aws_secretsmanager_secret_version.access_client.secret_string)
  zitadel       = "https://${local.issuer.host}"
  # The team's name, as the login redirect names it. Every tunnel behind Access checks the request's Access token itself
  # (cloudflared, "Protect with Access"): an Access policy opened by mistake does not open the service.
  access_team = regex("^https://([^.]+)\\.cloudflareaccess\\.com/", local.platform.staff.access.callback)[0]
}

# Created through the API on 2026-11-07. The team domain Cloudflare generated is kept:
# renaming it would move every login URL (and contract staff.access.callback).
resource "cloudflare_zero_trust_organization" "console" {
  account_id = var.account_id
  name       = "perfectory"
  # Pinned, never a provider default: true would make Access deny every hostname of the account's zones that no Access
  # application matches (id, tiles, profiles). The import's first apply (cloudflare-apply 48512170205)
  # updated this field without showing its value; the hostnames answered as before (coordinator, 09:3xZ).
  deny_unmatched_requests = false
  lifecycle {
    ignore_changes = [auth_domain]
  }
}

# Cloudflare's generic OIDC connector: the authorization code with PKCE (S256), the client's secret by HTTP Basic, which
# is the client's auth method at the Zitadel (OIDC_AUTH_METHOD_TYPE_BASIC). The endpoints are Zitadel's own, public
# through the identity tunnel (contract identity.public_paths /oauth/v2/). The email comes in the id token
# (id_token_userinfo_assertion).
# The state keeps config.client_secret: the Cloudflare provider has no write-only field for it; move it to one when it has (contract secrets.in_state).
resource "cloudflare_zero_trust_access_identity_provider" "console_zitadel" {
  account_id = var.account_id
  name       = "Zitadel"
  type       = "oidc"
  config = {
    client_id     = local.access_client.client_id
    client_secret = local.access_client.client_secret
    auth_url      = "${local.zitadel}/oauth/v2/authorize"
    token_url     = "${local.zitadel}/oauth/v2/token"
    certs_url     = "${local.zitadel}/oauth/v2/keys"
    # The staff organization (urn:zitadel:iam:org:id), as Dawneer asks: the login looks a user up there alone. Until the
    # identity configuration has written its id, the client's secret has none and Access asks as before.
    scopes           = compact(["openid", "email", "profile", try("urn:zitadel:iam:org:id:${local.access_client.org_id}", null)])
    pkce_enabled     = true
    email_claim_name = "email"
  }
}

# The account's one-time PIN provider leaves this stack's state and stays in the account: the console no longer allows it.
removed {
  from = cloudflare_zero_trust_access_identity_provider.console_pin
  lifecycle {
    destroy = false
  }
}

resource "cloudflare_zero_trust_access_policy" "console" {
  account_id = var.account_id
  name       = "staff"
  decision   = "allow"
  # Whoever the Zitadel provider signs in: its project's role check already refused everyone else (the host's
  # e-mail allowlist goes with this change).
  include = [{ login_method = { id = cloudflare_zero_trust_access_identity_provider.console_zitadel.id } }]
  lifecycle {
    # Cloudflare refuses to delete a policy an application holds: the application lets go first.
    create_before_destroy = true
    prevent_destroy       = true
  }
  depends_on = [cloudflare_zero_trust_organization.console]
}

resource "cloudflare_zero_trust_access_application" "console" {
  account_id                = var.account_id
  name                      = "dawneer"
  type                      = "self_hosted"
  domain                    = local.console_host
  destinations              = [{ type = "public", uri = local.console_host }]
  session_duration          = "24h"
  allowed_idps              = [cloudflare_zero_trust_access_identity_provider.console_zitadel.id]
  auto_redirect_to_identity = true
  app_launcher_visible      = false
  policies                  = [{ id = cloudflare_zero_trust_access_policy.console.id, precedence = 1 }]
  lifecycle {
    prevent_destroy = true
  }
}

resource "cloudflare_zero_trust_tunnel_cloudflared" "console" {
  account_id = var.account_id
  name       = local.platform.staff.console_tunnel
  config_src = "cloudflare"
}

resource "cloudflare_zero_trust_tunnel_cloudflared_config" "console" {
  account_id = var.account_id
  tunnel_id  = cloudflare_zero_trust_tunnel_cloudflared.console.id
  config = {
    ingress = [
      {
        hostname = local.console_host
        service  = local.console_origin
        origin_request = {
          access = { required = true, team_name = local.access_team, aud_tag = [cloudflare_zero_trust_access_application.console.aud] }
        }
      },
      { service = "http_status:404" },
    ]
  }
}

# Only once Access guards the hostname does the name resolve to the tunnel.
resource "cloudflare_dns_record" "console" {
  zone_id    = data.cloudflare_zone.issuer.zone_id
  name       = local.console_host
  type       = "CNAME"
  content    = "${cloudflare_zero_trust_tunnel_cloudflared.console.id}.cfargotunnel.com"
  proxied    = true
  ttl        = 1
  comment    = "Dawneer console tunnel"
  depends_on = [cloudflare_zero_trust_access_application.console]
}
