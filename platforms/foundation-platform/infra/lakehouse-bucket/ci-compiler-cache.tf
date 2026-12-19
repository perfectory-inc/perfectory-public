# CI's compiler cache (root ADR-0294 path B, W126e): the one sccache store every CI Rust build reads, the release
# builds inside BuildKit and the pull request and merge queue jobs alike. Only main writes it: the write token's
# S3 key pair is a secret of the GitHub environment ci-cache-write, which only main may enter; every other run
# gets the read-only token's pair, the repository secrets of the same names (CI_SCCACHE_ACCESS_KEY_ID,
# CI_SCCACHE_SECRET_ACCESS_KEY; an environment's secret wins over the repository's). Both tokens are scoped to
# this bucket alone. It is the bucket option A made by hand (perfectory-sccache): the problem was the read-write key
# every same-repository pull request held, not the bucket. Path B's objects live under their own prefix
# (tools/sccache.env SCCACHE_KEY_PREFIX), and the rule below deletes what that key wrote within 30 days. The prefix
# holds only once that key is gone: it can write under any prefix, so it is revoked before the new pairs are set, and
# the prefix is checked empty in between (root ADR-0294 path B).
#
# A tooling bucket, outside root ADR-0626 rule 9's data names (platform/definitions/platform.definition.json
# buckets_reason). It sits in this stack because this is the stack cloudflare-apply.yml applies to make R2
# buckets; the lakehouse bucket's resources do not read anything here, nor this anything of theirs.

locals {
  # The name's one home is tools/sccache.env, which every CI build that uses the store reads too.
  ci_compiler_cache_bucket = regex("(?m)^SCCACHE_BUCKET=(\\S+)$", file("${path.module}/../../../../tools/sccache.env"))[0]
}

# The bucket predates the stacks: imported, never created. Only its name is configured, so nothing the provider
# replaces on a change (its location) is ever planned; prevent_destroy refuses any plan that would remove it.
import {
  to = cloudflare_r2_bucket.ci_compiler_cache
  id = "${var.account_id}/${local.ci_compiler_cache_bucket}/default"
}

resource "cloudflare_r2_bucket" "ci_compiler_cache" {
  account_id = var.account_id
  name       = local.ci_compiler_cache_bucket

  lifecycle {
    prevent_destroy = true
  }
}

# sccache never deletes what it put, so without a rule the bucket only grows. An object is a compiled unit keyed by
# its inputs: one past 30 days is either unused or rebuilt once by the next build that needs it.
resource "cloudflare_r2_bucket_lifecycle" "ci_compiler_cache" {
  account_id  = var.account_id
  bucket_name = cloudflare_r2_bucket.ci_compiler_cache.name
  rules = [
    {
      id                                 = "compiled units expire after 30 days"
      enabled                            = true
      conditions                         = { prefix = "" }
      delete_objects_transition          = { condition = { type = "Age", max_age = 30 * 24 * 60 * 60 } }
      abort_multipart_uploads_transition = { condition = { type = "Age", max_age = 24 * 60 * 60 } }
    }
  ]
}

output "ci_compiler_cache_bucket" {
  description = "The bucket CI's sccache reads and main writes (root ADR-0294 path B)."
  value       = cloudflare_r2_bucket.ci_compiler_cache.name
}
