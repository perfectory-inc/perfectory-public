# The buckets of the stacks CI applies answer over TLS only (AWS S3 security best practices, Security Hub S3.5): here and
# not beside each bucket, because the ceiling lets no CI role set a bucket policy. The state bucket (infra/aws-base main.tf),
# the trail's (trail.tf) and the members' keys' (member-keys-guard.tf) say it in the policy they already have.

locals {
  tls_only_buckets = toset([
    local.contract.audit.bucket,
    local.contract.checks.load.results.bucket,
    local.contract.collect.work_store.bucket,
    local.contract.customer_photos.copy_bucket,
    local.contract.member_api.inquiry.bucket,
  ])
}

data "aws_iam_policy_document" "tls_only" {
  for_each = local.tls_only_buckets
  statement {
    sid       = "TlsOnly"
    effect    = "Deny"
    actions   = ["s3:*"]
    resources = ["arn:aws:s3:::${each.value}", "arn:aws:s3:::${each.value}/*"]
    principals {
      type        = "*"
      identifiers = ["*"]
    }
    condition {
      test     = "Bool"
      variable = "aws:SecureTransport"
      values   = ["false"]
    }
  }
}

resource "aws_s3_bucket_policy" "tls_only" {
  for_each = local.tls_only_buckets
  bucket   = each.value
  policy   = data.aws_iam_policy_document.tls_only[each.value].json
}
