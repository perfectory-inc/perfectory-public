# The lakehouse bucket as code (root ADR-0634 §8, coordinator 2026-12-02): the canonical R2 bucket the
# lakehouse lives in, imported once, and its whole lifecycle list. GitHub Actions applies it
# (.github/workflows/cloudflare-apply.yml, scripts/deploy/aws-stack.py, root ADR-0637) with the edge apply
# token; nobody clicks through the dashboard. The bucket's name is read from the R2 connection contract
# (connections.lakehouse); the lifecycle rules from config/lakehouse-bucket.contract.json, never copied here.
#
# Cloudflare's lifecycle API takes a bucket's list whole (PUT replaces it), so this module is the one
# writer of it: a rule not in the contract is a rule deleted at the next apply, and nothing else writes
# it (semgrep one-writer-of-the-lakehouse-lifecycle). The provider cannot import a lifecycle list, so the
# contract was seeded from the bucket's own list, read once, and its first apply writes the same rules
# back with the photo ladders' rule added. Removing the resource leaves the list as it was (the
# provider's delete is a no-op).
#
# CI's compiler cache bucket, which this stack also holds (imported), is ci-compiler-cache.tf (root ADR-0294 path B).

terraform {
  required_version = "1.13.11"
  required_providers {
    cloudflare = {
      source  = "cloudflare/cloudflare"
      version = "5.30.0"
    }
  }
  # The edge stacks' state bucket under this stack's key; aws-stack.py passes bucket, key and endpoint
  # (config/aws-platform.contract.json ci.cloudflare.stacks).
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
  # A new state: written with the edge state key from its first apply, no passphrase to fall back to.
  encryption {
    # Each data key is bound to this stack (KMS encryption context, shown in CloudTrail): a state of another edge
    # stack under the same key does not decrypt here. The method edge (the old name, no context) reads a state
    # written before the context (W142b, 2026-12-16) until this stack's next apply rewrites it; it goes once every
    # edge stack has applied since.
    key_provider "aws_kms" "edge_stack" {
      kms_key_id         = var.state_kms_key_id
      region             = var.state_kms_region
      key_spec           = "AES_256"
      encryption_context = { opentofu_stack = "lakehouse-bucket" }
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
  bucket   = jsondecode(file("${path.module}/../../config/r2-connections.contract.json")).connections.lakehouse.expected_values.FOUNDATION_PLATFORM_R2_LAKEHOUSE_BUCKET
  contract = jsondecode(file("${path.module}/../../config/lakehouse-bucket.contract.json"))
  rules    = local.contract.lifecycle.rules
  # The bucket lock is read from the file the Bronze epoch also reads (bronze_epoch.rs), in the API's own shape.
  lock = jsondecode(file("${path.module}/../cloudflare/${local.bucket}.bucket-lock.json"))
}

provider "cloudflare" {}

# The bucket predates the stacks: imported, never created. Only its name is configured, so nothing the
# provider replaces on a change (its location) is ever planned; prevent_destroy refuses any plan that
# would remove it.
import {
  to = cloudflare_r2_bucket.lakehouse
  id = "${var.account_id}/${local.bucket}/default"
}

resource "cloudflare_r2_bucket" "lakehouse" {
  account_id = var.account_id
  name       = local.bucket

  lifecycle {
    prevent_destroy = true
  }
}

resource "cloudflare_r2_bucket_lifecycle" "lakehouse" {
  account_id  = var.account_id
  bucket_name = cloudflare_r2_bucket.lakehouse.name
  rules = [
    for rule in local.rules : {
      id         = rule.id
      enabled    = true
      conditions = { prefix = rule.prefix }
      delete_objects_transition = can(rule.delete_after_seconds) ? {
        condition = { type = "Age", max_age = rule.delete_after_seconds }
      } : null
      abort_multipart_uploads_transition = can(rule.abort_multipart_uploads_after_seconds) ? {
        condition = { type = "Age", max_age = rule.abort_multipart_uploads_after_seconds }
      } : null
    }
  ]
}

# The bucket lock as code: until now it was put by hand and only recorded in the file. Cloudflare's lock API also
# takes the list whole and the provider cannot import it, so this is its one writer and its first apply puts the
# recorded rules back unchanged. A lock rule beats a lifecycle rule and refuses a delete or an overwrite of a
# Bronze object younger than its age; Bronze pages are written create-only, so no writer needs either.
resource "cloudflare_r2_bucket_lock" "lakehouse" {
  account_id  = var.account_id
  bucket_name = cloudflare_r2_bucket.lakehouse.name
  rules = [
    for rule in local.lock.rules : {
      id      = rule.id
      enabled = rule.enabled
      prefix  = rule.prefix
      condition = {
        type            = rule.condition.type
        max_age_seconds = try(rule.condition.maxAgeSeconds, null)
        date            = try(rule.condition.date, null)
      }
    }
  ]
}

output "lifecycle_rule_ids" {
  description = "The rules the bucket holds after the apply, in the contract's order."
  value       = [for rule in local.rules : rule.id]
}
