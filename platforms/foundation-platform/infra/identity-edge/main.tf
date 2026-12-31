# The identity service's edge as code (owner 2026-12-04; coordinator D1, option A; contract identity.reason): the
# remotely managed tunnel the identity task's cloudflared connects with, its one route to Zitadel's port in that task,
# the DNS record of the public issuer once the service is serving, the Worker that counts each visitor in front of it,
# and the Secrets Manager secret that holds the tunnel's token. GitHub Actions applies it
# (.github/workflows/cloudflare-apply.yml, scripts/deploy/aws-stack.py) with the edge apply token, which
# holds account Cloudflare Tunnel Edit for this (the tunnel's token is readable with Tunnel Write only: provider docs,
# zero_trust_tunnel_cloudflared_token), and the role perfectory-ci-cloudflare, whose apply policy reaches that one
# secret only. The host and issuer are read from the identity endpoints contract, never copied here.

terraform {
  required_version = "1.13.13"
  required_providers {
    cloudflare = {
      source  = "cloudflare/cloudflare"
      version = "5.30.0"
    }
    aws = {
      source  = "hashicorp/aws"
      version = "6.72.0"
    }
    random = {
      source  = "hashicorp/random"
      version = "3.9.1"
    }
  }
  # The edge stacks' state bucket under its own key; aws-stack.py passes bucket, key, endpoint and the
  # bucket's R2 key pair (config/aws-platform.contract.json ci.cloudflare).
  backend "s3" {
    region                      = "auto"
    use_lockfile                = true
    use_path_style              = true
    skip_credentials_validation = true
    skip_region_validation      = true
    skip_requesting_account_id  = true
    skip_metadata_api_check     = true
    skip_s3_checksum            = true
  }
  # Encrypted with the edge state key in the platform account's KMS (alias/perfectory-edge-state): the
  # role perfectory-ci-cloudflare and the SSO admin read it, and no passphrase exists. The host's apply
  # rewrote the state with the key once (W123 P4a, the passphrase as the fallback); the fallback is gone
  # since. The key provider and method names are kept: a renamed one cannot read what it wrote.
  encryption {
    # Each data key is bound to this stack (KMS encryption context, shown in CloudTrail): a state of another edge
    # stack under the same key does not decrypt here. The method edge (the old name, no context) reads a state
    # written before the context (W142b, 2026-12-16) until this stack's next apply rewrites it; it goes once every
    # edge stack has applied since.
    key_provider "aws_kms" "edge_stack" {
      kms_key_id         = var.state_kms_key_id
      region             = var.state_kms_region
      key_spec           = "AES_256"
      encryption_context = { opentofu_stack = "identity-edge" }
    }
    key_provider "aws_kms" "edge" {
      kms_key_id = var.state_kms_key_id
      region     = var.state_kms_region
      key_spec   = "AES_256"
    }
    method "aes_gcm" "edge_stack" {
      keys = key_provider.aws_kms.edge_stack
    }
    method "aes_gcm" "edge" {
      keys = key_provider.aws_kms.edge
    }
    state {
      method   = method.aes_gcm.edge_stack
      enforced = true
      fallback {
        method = method.aes_gcm.edge
      }
    }
    plan {
      method   = method.aes_gcm.edge_stack
      enforced = true
    }
  }
}

variable "account_id" {
  type = string
}

variable "state_kms_key_id" {
  description = "The edge state key: alias/perfectory-edge-state in the platform account (W123)."
  type        = string
}

variable "state_kms_region" {
  description = "The region of the edge state key (the platform account's region)."
  type        = string
}


locals {
  issuer    = jsondecode(file("${path.module}/../../../identity-platform/config/identity-runtime-endpoints.contract.json")).public_issuer
  platform  = jsondecode(file("${path.module}/../../config/aws-platform.contract.json"))
  identity  = local.platform.identity
  hostname  = local.issuer.host
  labels    = split(".", local.hostname)
  zone_name = join(".", slice(local.labels, length(local.labels) - 2, length(local.labels)))
  # Where the Seoul front asks for the issuer (config/cdn-front-door.contract.json doors.accounts; infra/cdn). Both names
  # answer alike until the front has the public one.
  issuer_origin = local.api_edge_front.doors.accounts.origin_hostname
  issuer_hosts  = { public = local.hostname, origin = local.issuer_origin }
  # A script's content is one file, so visitor.mjs goes into each Worker in the place of its import.
  visitor_import = "import { visitorAddress, visitorKey } from \"./visitor.mjs\";\n"
  visitor_source = replace(file("${path.module}/visitor.mjs"), "export function", "function")
  # cloudflared matches an ingress rule's path as a regular expression (Go RE2) on the request path (contract
  # identity.public_paths). After a prefix no `..`, `%` or backslash may follow (RE2 has no lookahead: a dot is
  # followed by a non-dot), so no dot segment or encoded slash reaches past the prefix (W130 security review).
  safe_rest   = "(?:[^.%\\\\]|\\.[^.%\\\\])*\\.?$"
  public_path = "^(?:${join("|", [for path in local.identity.public_paths : replace(path, ".", "\\.")])})${local.safe_rest}"
  # Zitadel's Login V2 is its own container in the task (infra/aws identity.tf): its paths go to it, the rest to Zitadel.
  login_path = "^${replace(local.identity.service.login_path, ".", "\\.")}${local.safe_rest}"
}

provider "cloudflare" {}

provider "aws" {
  # The credentials are the caller's: in CI the role the workflow assumed, on the laptop AWS_PROFILE.
  region              = local.platform.region
  allowed_account_ids = [local.platform.account.id]
}

data "cloudflare_zone" "issuer" {
  filter = {
    name = local.zone_name
  }
}

resource "cloudflare_zero_trust_tunnel_cloudflared" "identity" {
  account_id = var.account_id
  name       = "perfectory-identity"
  config_src = "cloudflare"
}

# Only the public paths reach Zitadel (contract identity.public_paths: the login, OIDC and OAuth, discovery, the login's
# assets, external identity providers' callbacks); every other path, the management, admin and system APIs and the
# Zitadel console among them, answers 404 here (W130 security review): staff administer Zitadel through SSM port
# forwarding, which is also where its gRPC goes, since cloudflared cannot force HTTP/2 to the origin (Zitadel docs,
# Cloudflare tunnel). Zitadel serves plain HTTP in the task (TLS mode external) and keeps the Host header sent.
resource "cloudflare_zero_trust_tunnel_cloudflared_config" "identity" {
  account_id = var.account_id
  tunnel_id  = cloudflare_zero_trust_tunnel_cloudflared.identity.id
  config = {
    # On the origin name too they are asked as the public one, by which they know themselves.
    ingress = [
      { hostname = local.hostname, path = local.login_path, service = "http://localhost:${local.identity.service.login_port}" },
      { hostname = local.hostname, path = local.public_path, service = "http://localhost:${local.issuer.origin_port}" },
      { hostname = local.issuer_origin, path = local.login_path, service = "http://localhost:${local.identity.service.login_port}", origin_request = { http_host_header = local.hostname } },
      { hostname = local.issuer_origin, path = local.public_path, service = "http://localhost:${local.issuer.origin_port}", origin_request = { http_host_header = local.hostname } },
      { service = "http_status:404" },
    ]
  }
}

# The issuer's name resolves to the tunnel only once the service serves (contract identity.serving).
resource "cloudflare_dns_record" "issuer" {
  zone_id = data.cloudflare_zone.issuer.zone_id
  name    = local.hostname
  type    = "CNAME"
  content = "${cloudflare_zero_trust_tunnel_cloudflared.identity.id}.cfargotunnel.com"
  proxied = true
  ttl     = 1
  comment = "Identity (Zitadel) tunnel, W130"

  lifecycle {
    enabled = local.identity.serving
  }
}

# The record the issuer's move made for accounts.perfectory.io, back to the one name (owner 2026-12-23).
moved {
  from = cloudflare_dns_record.issuer["accounts.perfectory.io"]
  to   = cloudflare_dns_record.issuer
}

resource "cloudflare_dns_record" "issuer_origin" {
  zone_id = data.cloudflare_zone.issuer.zone_id
  name    = local.issuer_origin
  type    = "CNAME"
  content = "${cloudflare_zero_trust_tunnel_cloudflared.identity.id}.cfargotunnel.com"
  proxied = true
  ttl     = 1
  comment = "Identity (Zitadel) tunnel, asked by the Seoul front"
  # Counted from its first request.
  depends_on = [cloudflare_workers_route.login_edge]

  lifecycle {
    enabled = local.identity.serving
  }
}

# Every request for the issuer goes through it, counted by visitor (contract identity.rate_limit).
resource "cloudflare_workers_script" "login_edge" {
  account_id         = var.account_id
  script_name        = local.identity.rate_limit.worker
  content            = replace(file("${path.module}/login-edge.mjs"), local.visitor_import, local.visitor_source)
  main_module        = "login-edge.mjs"
  compatibility_date = local.identity.rate_limit.compatibility_date
  bindings = [
    { type = "plain_text", name = "UNCOUNTED_PATHS", text = join(",", local.identity.rate_limit.uncounted) },
    { type = "plain_text", name = "VIEWER_ADDRESS_HEADER", text = local.api_edge_viewer.viewer_address_header },
    { type = "plain_text", name = "VIEWER_ADDRESS_ASN", text = tostring(local.api_edge_viewer.viewer_address_asn) },
    { type = "plain_text", name = "LOAD_ADDRESS", text = local.platform.network.egress.address },
    { type = "plain_text", name = "LOAD_UNTIL", text = tostring(coalesce(local.identity.rate_limit.load_test_exempt_until_unix, 0)) },
    { type = "plain_text", name = "RETRY_AFTER_SECONDS", text = tostring(local.identity.rate_limit.period_seconds) },
    {
      type         = "ratelimit"
      name         = "VISITOR_RATE_LIMIT"
      namespace_id = local.identity.rate_limit.namespace_id
      simple       = { limit = local.identity.rate_limit.requests_per_period, period = local.identity.rate_limit.period_seconds }
    },
  ]
  # No request log: a sign-in's address holds one-time codes.
  observability = { enabled = false }
}

resource "cloudflare_workers_route" "login_edge" {
  for_each = local.issuer_hosts
  zone_id  = data.cloudflare_zone.issuer.zone_id
  pattern  = "${each.value}/*"
  script   = cloudflare_workers_script.login_edge.script_name
}

# The links Zitadel mails to its closed old login page, sent on to the page people use (contract identity.mail_links).
resource "cloudflare_workers_script" "login_links" {
  account_id         = var.account_id
  script_name        = local.identity.mail_links.worker
  content            = file("${path.module}/login-links.mjs")
  main_module        = "login-links.mjs"
  compatibility_date = local.identity.mail_links.compatibility_date
  # No request log: a link's address holds a one-time code.
  observability = { enabled = false }
}

# The longer pattern wins over login_edge's.
resource "cloudflare_workers_route" "login_links" {
  for_each = local.issuer_hosts
  zone_id  = data.cloudflare_zone.issuer.zone_id
  pattern  = "${each.value}${local.identity.mail_links.path}*"
  script   = cloudflare_workers_script.login_links.script_name
}

moved {
  from = cloudflare_workers_route.login_links
  to   = cloudflare_workers_route.login_links["public"]
}

# The state keeps its token: the Cloudflare provider has no write-only field for it; move it to one when it has (contract secrets.in_state).
data "cloudflare_zero_trust_tunnel_cloudflared_token" "identity" {
  account_id = var.account_id
  tunnel_id  = cloudflare_zero_trust_tunnel_cloudflared.identity.id
}

# This stack owns the secret and its value: no other stack has to exist first. The identity service reads it by name.
resource "aws_secretsmanager_secret" "tunnel" {
  name        = local.identity.tunnel_secret
  description = "The identity task's Cloudflare tunnel token (${local.hostname}); written by infra/identity-edge only."
}

# Write-only: the value is not kept in this resource's state; a new tunnel token is written by raising the version.
resource "aws_secretsmanager_secret_version" "tunnel" {
  secret_id                = aws_secretsmanager_secret.tunnel.id
  secret_string_wo         = data.cloudflare_zero_trust_tunnel_cloudflared_token.identity.token
  secret_string_wo_version = 1
}

# The console's tunnel (console-edge.tf makes it and its route to Dawneer on 127.0.0.1:3120): the staff task runs its
# connector (contract staff.console_tunnel), so this stack keeps that tunnel's token in the staff task's secret, the
# same way as the identity tunnel's.
# The state keeps its token: the Cloudflare provider has no write-only field for it; move it to one when it has (contract secrets.in_state).
data "cloudflare_zero_trust_tunnel_cloudflared_token" "console" {
  account_id = var.account_id
  tunnel_id  = cloudflare_zero_trust_tunnel_cloudflared.console.id
}

resource "aws_secretsmanager_secret" "staff_tunnel" {
  name        = local.platform.staff.tunnel_secret
  description = "The console tunnel's token (${local.platform.staff.console_tunnel}), for the staff task's cloudflared; written by infra/identity-edge only."
}

resource "aws_secretsmanager_secret_version" "staff_tunnel" {
  secret_id                = aws_secretsmanager_secret.staff_tunnel.id
  secret_string_wo         = data.cloudflare_zero_trust_tunnel_cloudflared_token.console.token
  secret_string_wo_version = 1
}
