# The console's edge (root ADR-0436 2026-12-10 addendum, W130c, coordinator decision B): the Access organization, the
# console's identity provider, policy and application, its tunnel, the tunnel's route and its DNS record. The host's
# edge apply (infra/edge, edge_settings.py) made them and has failed every run since 2026-12-04 (its token answers
# 401); this stack adopts them as they are, by import, so nothing is destroyed or re-created: each import block finds
# its resource by what the host stack named it (the data sources below). A plan that destroys or replaces the
# application, the tunnel or the record is a stop. The identity provider moves to the AWS Zitadel in the next change;
# until then the policy's allowlist is the host's as it stands (ignore_changes: this stack never read that list).

locals {
  console_app    = one([for app in jsondecode(file("${path.module}/../../../identity-platform/config/staff-console-applications.v1.json")).applications : app if app.name == "dawneer"])
  console_host   = regex("^https://([^/:]+)/", local.console_app.redirect_uris[0])[0]
  console_origin = "http://${yamldecode(file("${path.module}/../../compose.console.yml")).services.dawneer.environment.DAWNEER_BIND}"
}

data "cloudflare_zero_trust_access_identity_providers" "account" {
  account_id = var.account_id
}

data "cloudflare_zero_trust_access_policies" "account" {
  account_id = var.account_id
}

data "cloudflare_zero_trust_access_applications" "console" {
  account_id = var.account_id
  domain     = local.console_host
  exact      = true
}

data "cloudflare_dns_records" "console" {
  zone_id = data.cloudflare_zone.issuer.zone_id
  type    = "CNAME"
  name = {
    exact = local.console_host
  }
}

import {
  to = cloudflare_zero_trust_organization.console
  id = var.account_id
}

import {
  to = cloudflare_zero_trust_access_identity_provider.console_pin
  id = "accounts/${var.account_id}/${one([for idp in data.cloudflare_zero_trust_access_identity_providers.account.result : idp.id if idp.type == "onetimepin"])}"
}

import {
  to = cloudflare_zero_trust_access_policy.console
  id = "${var.account_id}/${one([for policy in data.cloudflare_zero_trust_access_policies.account.result : policy.id if policy.name == "staff"])}"
}

import {
  to = cloudflare_zero_trust_access_application.console
  id = "accounts/${var.account_id}/${one(data.cloudflare_zero_trust_access_applications.console.result).id}"
}

import {
  to = cloudflare_zero_trust_tunnel_cloudflared.console
  id = "${var.account_id}/${data.cloudflare_zero_trust_tunnel_cloudflared.console.id}"
}

import {
  to = cloudflare_zero_trust_tunnel_cloudflared_config.console
  id = "${var.account_id}/${data.cloudflare_zero_trust_tunnel_cloudflared.console.id}"
}

import {
  to = cloudflare_dns_record.console
  id = "${data.cloudflare_zone.issuer.zone_id}/${one(data.cloudflare_dns_records.console.result).id}"
}

# Created through the API on 2026-11-07 (root ADR-0436 Context). The team domain Cloudflare generated is kept:
# renaming it would move every login URL (and contract staff.access.callback).
resource "cloudflare_zero_trust_organization" "console" {
  account_id = var.account_id
  name       = "perfectory"
  # Pinned, never a provider default: true would make Access deny every hostname of the account's zones that no Access
  # application matches (id, tiles, profiles, web-preview). The import's first apply (cloudflare-apply 48512170205)
  # updated this field without showing its value; the hostnames answered as before (coordinator, 09:3xZ).
  deny_unmatched_requests = false
  lifecycle {
    ignore_changes = [auth_domain]
  }
}

resource "cloudflare_zero_trust_access_identity_provider" "console_pin" {
  account_id = var.account_id
  name       = "One-time PIN"
  type       = "onetimepin"
  config     = {}
}

resource "cloudflare_zero_trust_access_policy" "console" {
  account_id = var.account_id
  name       = "staff"
  decision   = "allow"
  # Imported, so this is never sent: the host's allowlist stays as it is. Were the policy ever created from here, this
  # include matches nobody (the reserved .invalid domain): it fails closed, never open.
  include = [{ email_domain = { domain = "invalid" } }]
  lifecycle {
    # The next change replaces the allowlist with the Zitadel provider's logins.
    ignore_changes  = [include]
    prevent_destroy = true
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
  allowed_idps              = [cloudflare_zero_trust_access_identity_provider.console_pin.id]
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
      { hostname = local.console_host, service = local.console_origin },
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
  comment    = "Dawneer console tunnel (root ADR-0436)"
  depends_on = [cloudflare_zero_trust_access_application.console]
}
