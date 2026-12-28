# Gongzzang's edge (owner 2026-12-19, decision 8; contract gongzzang_app): its tunnel, the tunnel's route to the web on the
# task's loopback, and the token in the task's secret. The task (infra/aws gongzzang.tf) runs the connector. Anyone
# opens the site (owner 2026-12-27; docs/scale-ledger.md S85): the web counts each address's requests itself (proxy.ts).
#
# The Seoul front answers the public hostname (infra/cdn) and asks the web on the tunnel's origin name.

locals {
  gongzzang         = local.platform.gongzzang_app
  gongzzang_running = local.gongzzang.service.scaling.min_tasks > 0
  # The product's public hostname, written nowhere in the platform's contract: the host of the member application's
  # first redirect URI (identity-platform config/member-applications.v1.json; infra/aws gongzzang.tf reads the same).
  gongzzang_hostname = regex("^https://([^/]+)/", one([for app in jsondecode(file("${path.module}/../../../identity-platform/config/member-applications.v1.json")).applications :
  app.redirect_uris[0] if app.name == trimsuffix(local.gongzzang.client_result, "_client_id")]))[0]
  # Where the Seoul front asks for the web (config/cdn-front-door.contract.json doors.gongzzang; infra/cdn).
  gongzzang_origin = local.api_edge_front.doors.gongzzang.origin_hostname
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
      {
        hostname = local.gongzzang_hostname
        service  = "http://127.0.0.1:${local.gongzzang.service.web_port}"
      },
      {
        hostname = local.gongzzang_origin
        service  = "http://127.0.0.1:${local.gongzzang.service.web_port}"
        # The web answers as its public hostname, whichever name it was asked on.
        origin_request = { http_host_header = local.gongzzang_hostname }
      },
      { service = "http_status:404" },
    ]
  }
}

# The load test's Access service token, a policy of it and its pair in a secret only the load role reads (infra/aws
# check.tf). No application holds the policy since the site opened, and the load test still sends the pair, which nothing
# checks; they go in the next landing, once this one has run: until then this commit alone is what closes the site again.
# The state keeps its client_secret: the Cloudflare provider has no write-only field for it; move it to one when it has (contract secrets.in_state).
resource "cloudflare_zero_trust_access_service_token" "gongzzang_load" {
  account_id = var.account_id
  name       = "${local.gongzzang.tunnel}-load-test"
  duration   = "forever"
}

resource "cloudflare_zero_trust_access_policy" "gongzzang_load" {
  account_id = var.account_id
  name       = "${local.gongzzang.tunnel}-load-test"
  decision   = "non_identity"
  include    = [{ service_token = { token_id = cloudflare_zero_trust_access_service_token.gongzzang_load.id } }]
  # Cloudflare refuses to delete a policy an application holds: the application lets go first.
  lifecycle { create_before_destroy = true }
}

resource "aws_secretsmanager_secret" "gongzzang_load_access" {
  name        = local.gongzzang.load_access_secret
  description = "The load test's Access service token to the Gongzzang site (${local.gongzzang_hostname}); written by infra/identity-edge only."
}

resource "aws_secretsmanager_secret_version" "gongzzang_load_access" {
  secret_id = aws_secretsmanager_secret.gongzzang_load_access.id
  secret_string_wo = jsonencode({
    client_id     = cloudflare_zero_trust_access_service_token.gongzzang_load.client_id
    client_secret = cloudflare_zero_trust_access_service_token.gongzzang_load.client_secret
  })
  secret_string_wo_version = 1
}

# The public hostname's record is the Seoul front's now (infra/cdn takes it as it is and points it at the front), so no
# moment is without it. One-time: this block goes once both stacks have applied, and the tunnel's public hostname with it.
removed {
  from = cloudflare_dns_record.gongzzang
  lifecycle {
    destroy = false
  }
}

resource "cloudflare_dns_record" "gongzzang_origin" {
  count   = local.gongzzang_running ? 1 : 0
  zone_id = data.cloudflare_zone.issuer.zone_id
  name    = local.gongzzang_origin
  type    = "CNAME"
  content = "${cloudflare_zero_trust_tunnel_cloudflared.gongzzang.id}.cfargotunnel.com"
  proxied = true
  ttl     = 1
  comment = "Gongzzang web tunnel, asked by the Seoul front"
}

# The state keeps its token: the Cloudflare provider has no write-only field for it; move it to one when it has (contract secrets.in_state).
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
