# The buckets of the stacks CI applies answer over TLS only (AWS S3 security best practices, Security Hub S3.5): here and
# not beside each bucket, because a bucket's policy is this layer's to set. The state bucket (infra/aws-base main.tf),
# the trail's (trail.tf), the records' of what is said (said.tf) and the members' keys' (member-keys-guard.tf) say it in the policy they already have.

locals {
  tls_only_buckets = toset([
    local.contract.audit.bucket,
    local.contract.checks.load.results.bucket,
    local.contract.collect.work_store.bucket,
    local.contract.customer_photos.copy_bucket,
    local.contract.member_api.inquiry.bucket,
    local.contract.member_api.papers.bucket,
    local.warehouse.bucket,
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
  # Those of these buckets this layer makes itself (below, tables.tf); the others stand already.
  depends_on = [aws_s3_bucket_public_access_block.member_papers, aws_s3_bucket_public_access_block.tables]
}

# A new bucket is made here, before the stack that uses it (infra/aws): that stack's apply may set no policy, and this one
# has no bucket to set it on until it is made. So no bucket is ever without the rule, and only a person deletes it (keep.tf).
resource "aws_s3_bucket" "member_papers" {
  bucket = local.contract.member_api.papers.bucket
  lifecycle {
    prevent_destroy = true
  }
}

resource "aws_s3_bucket_public_access_block" "member_papers" {
  bucket                  = aws_s3_bucket.member_papers.id
  block_public_acls       = true
  block_public_policy     = true
  ignore_public_acls      = true
  restrict_public_buckets = true
}
