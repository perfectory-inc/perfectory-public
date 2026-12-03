# CI's compiler cache (root ADR-0294 path B, W126d): the one sccache store every CI Rust build reads, the release
# builds inside BuildKit and the pull request and merge queue jobs alike. Only main writes it: the write token's
# S3 key pair is a secret of the GitHub environment ci-cache-write, which only main may enter; every other run
# gets the read-only token's pair, the repository secrets of the same names (CI_SCCACHE_ACCESS_KEY_ID,
# CI_SCCACHE_SECRET_ACCESS_KEY; an environment's secret wins over the repository's). Both tokens are scoped to
# this bucket alone. A new bucket, not perfectory-sccache: every same-repository pull request held a read-write
# key to that one (root ADR-0294 option A), so whatever it holds may have been written by any branch, and a
# release build that read it could sign what a branch planted (NV-8). That bucket and its key retire once this
# one serves CI.
#
# A tooling bucket, outside root ADR-0626 rule 9's data names (definitions/platform.definition.json
# buckets_reason). It sits in this stack because this is the stack cloudflare-apply.yml applies to make R2
# buckets; the lakehouse bucket's resources do not read anything here, nor this anything of theirs.

locals {
  # The name's one home is tools/sccache.env, which every CI build that uses the store reads too.
  ci_compiler_cache_bucket = regex("(?m)^SCCACHE_BUCKET=(\\S+)$", file("${path.module}/../../../../tools/sccache.env"))[0]
}

resource "cloudflare_r2_bucket" "ci_compiler_cache" {
  account_id = var.account_id
  name       = local.ci_compiler_cache_bucket
  # GitHub's hosted runners, which do all the reading and writing, run in North America; best effort, honoured
  # only at creation.
  location = "enam"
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
