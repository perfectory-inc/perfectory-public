# The production shape ledger's bucket as code (root ADR-0476): the R2 bucket the host's shape ledger
# check publishes production's table shapes to, the lock rules that make its objects and heads'
# history append-only, and the custom domain CI reads it through anonymously. GitHub Actions applies
# it (.github/workflows/cloudflare-apply.yml, scripts/deploy/aws-stack.py, root ADR-0637) with the
# edge apply token; nobody clicks through the dashboard. The bucket name and the public origin are read
# from the R2 connection contract (generated from definitions/platform.definition.json).

terraform {
  required_version = "1.13.11"
  required_providers {
    cloudflare = {
      source  = "cloudflare/cloudflare"
      version = "5.28.1"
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
  # Encrypted with the edge state key in the platform account's KMS (alias/perfectory-edge-state, root
  # ADR-0637): the role perfectory-ci-cloudflare and the SSO admin read it, and no passphrase exists. The
  # host's apply rewrote the state with the key once (W123 P4a, the passphrase as the fallback); the
  # fallback is gone since. The key provider and method names are kept: a renamed one cannot read what
  # it wrote.
  encryption {
    # Each data key is bound to this stack (KMS encryption context, shown in CloudTrail): a state of another edge
    # stack under the same key does not decrypt here. The method edge (the old name, no context) reads a state
    # written before the context (W142b, 2026-12-16) until this stack's next apply rewrites it; it goes once every
    # edge stack has applied since.
    key_provider "aws_kms" "edge_stack" {
      kms_key_id         = var.state_kms_key_id
      region             = var.state_kms_region
      key_spec           = "AES_256"
      encryption_context = { opentofu_stack = "shape-ledger" }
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
  # Of that generated, often changing contract only these two are the ledger's input (root ADR-0476).
  ledger          = jsondecode(file("${path.module}/../../config/r2-connections.contract.json")).connections.shape_ledger.expected_values
  bucket          = local.ledger.FOUNDATION_PLATFORM_R2_SHAPE_LEDGER_BUCKET
  public_base_url = local.ledger.FOUNDATION_PLATFORM_R2_SHAPE_LEDGER_PUBLIC_BASE_URL
  hostname        = trimprefix(local.public_base_url, "https://")
  labels          = split(".", local.hostname)
  zone_name       = join(".", slice(local.labels, length(local.labels) - 2, length(local.labels)))
}

provider "cloudflare" {}

data "cloudflare_zone" "ledger" {
  filter = {
    name = local.zone_name
  }
}

resource "cloudflare_r2_bucket" "ledger" {
  account_id = var.account_id
  name       = local.bucket
  # The host that writes it is in Korea; best effort, honoured only at creation.
  location = "apac"
}

# Append-only (root ADR-0476 §2): a shape object and a head's history entry can be neither replaced
# nor deleted, by anyone, ever. The heads shape-ledger/latest.json and parcel-editions/latest.json are
# the keys outside the rules (root ADR-0490 §5 added the parcel-editions/ pair: the copies of the host
# promotions ledger CI reads, and their heads' history). The rules are written in the order of their
# id: the API returns them sorted by id and provider 5.28.1 compares the list in order, so any other
# order re-applies the same rules on every apply and fails the daily drift plan
# (cloudflare/terraform-provider-cloudflare#7476, fixed in 5.30.0).
resource "cloudflare_r2_bucket_lock" "ledger" {
  account_id  = var.account_id
  bucket_name = cloudflare_r2_bucket.ledger.name
  rules = [
    {
      id        = "head history is kept forever"
      prefix    = "shape-ledger/history/"
      enabled   = true
      condition = { type = "Indefinite" }
    },
    {
      id        = "promotions head history is kept forever"
      prefix    = "parcel-editions/history/"
      enabled   = true
      condition = { type = "Indefinite" }
    },
    {
      id        = "promotions ledgers are kept forever"
      prefix    = "parcel-editions/objects/"
      enabled   = true
      condition = { type = "Indefinite" }
    },
    {
      id        = "shape objects are kept forever"
      prefix    = "shape-ledger/objects/"
      enabled   = true
      condition = { type = "Indefinite" }
    },
  ]
}

# Public read: the ledgers carry table and column names this public repository has always carried.
resource "cloudflare_r2_custom_domain" "ledger" {
  account_id  = var.account_id
  bucket_name = cloudflare_r2_bucket.ledger.name
  domain      = local.hostname
  zone_id     = data.cloudflare_zone.ledger.zone_id
  enabled     = true
  min_tls     = "1.2"
  lifecycle {
    precondition {
      condition     = can(regex("^https://[a-z0-9.-]+$", local.public_base_url))
      error_message = "The ledger's public base URL (r2-connections contract) is https://<hostname> with no path."
    }
  }
}
