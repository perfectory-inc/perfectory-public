# The identity service's edge as code (owner 2026-12-04; coordinator D1, option A; contract identity.reason): the
# remotely managed tunnel the identity task's cloudflared connects with, its one route to Zitadel's port in that task,
# the DNS record of the public issuer once the service is serving, one rate-limiting rule on the login and token paths,
# and the Secrets Manager secret that holds the tunnel's token. GitHub Actions applies it
# (.github/workflows/cloudflare-apply.yml, scripts/deploy/aws-stack.py) with the edge apply token, which
# holds account Cloudflare Tunnel Edit for this (the tunnel's token is readable with Tunnel Write only: provider docs,
# zero_trust_tunnel_cloudflared_token), and the role perfectory-ci-cloudflare, whose apply policy reaches that one
# secret only. The host and issuer are read from the identity endpoints contract, never copied here.

terraform {
  required_version = "1.13.11"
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
  issuer   = jsondecode(file("${path.module}/../../../identity-platform/config/identity-runtime-endpoints.contract.json")).public_issuer
  platform = jsondecode(file("${path.module}/../../config/aws-platform.contract.json"))
  identity = local.platform.identity
  hostname = local.issuer.host
  # The issuer's name and the names served beside it while the issuer moves (contract public_issuer.also_served).
  hostnames = toset(concat([local.hostname], try(local.issuer.also_served, [])))
  labels    = split(".", local.hostname)
  zone_name = join(".", slice(local.labels, length(local.labels) - 2, length(local.labels)))
  # Cloudflare rate-limiting expressions on the Free plan take the path field only (contract identity.rate_limit).
  limited_paths = join(" or ", [for path in local.identity.rate_limit.paths : "starts_with(http.request.uri.path, \"${path}\")"])
  # cloudflared matches an ingress rule's path as a regular expression (Go RE2) on the request path (contract
  # identity.public_paths). After a prefix no `..`, `%` or backslash may follow (RE2 has no lookahead: a dot is
  # followed by a non-dot), so no dot segment or encoded slash reaches past the prefix (W130 security review).
  safe_rest   = "(?:[^.%\\\\]|\\.[^.%\\\\])*\\.?$"
  public_path = "^(?:${join("|", [for path in local.identity.public_paths : replace(path, ".", "\\.")])})${local.safe_rest}"
  # Zitadel's Login V2 is its own container in the task (infra/aws identity.tf): its paths go to it, the rest to Zitadel.
  login_path = "^${replace(local.identity.service.login_path, ".", "\\.")}${local.safe_rest}"
  # Each name's routes: Login V2's paths first, to its own container; then every public path to Zitadel.
  routes = [
    { path = local.login_path, service = "http://localhost:${local.identity.service.login_port}" },
    { path = local.public_path, service = "http://localhost:${local.issuer.origin_port}" },
  ]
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
    ingress = concat([for pair in setproduct(sort(local.hostnames), local.routes) : merge(pair[1], { hostname = pair[0] })],
    [{ service = "http_status:404" }])
  }
}

# The issuer's name resolves to the tunnel only once the service serves (contract identity.serving).
resource "cloudflare_dns_record" "issuer" {
  for_each = local.identity.serving ? local.hostnames : toset([])
  zone_id  = data.cloudflare_zone.issuer.zone_id
  name     = each.key
  type     = "CNAME"
  content  = "${cloudflare_zero_trust_tunnel_cloudflared.identity.id}.cfargotunnel.com"
  proxied  = true
  ttl      = 1
  comment  = "Identity (Zitadel) tunnel, W130"
}

# The issuer's one record became the first of the served names' records.
moved {
  from = cloudflare_dns_record.issuer
  to   = cloudflare_dns_record.issuer["id.perfectory.io"]
}

resource "cloudflare_ruleset" "identity_rate_limit" {
  zone_id     = data.cloudflare_zone.issuer.zone_id
  name        = "identity login rate limit"
  description = "Too many login or token requests from one address (contract identity.rate_limit, W130)."
  kind        = "zone"
  phase       = "http_ratelimit"
  rules = [{
    ref         = "identity_login"
    description = "The login and token paths, per address."
    expression  = local.limited_paths
    action      = "block"
    enabled     = true
    ratelimit = {
      characteristics     = ["cf.colo.id", "ip.src"]
      period              = local.identity.rate_limit.period_seconds
      requests_per_period = local.identity.rate_limit.requests_per_period
      mitigation_timeout  = local.identity.rate_limit.mitigation_timeout_seconds
    }
  }]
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
