# Each member's data key, wrapped by the contact key, outside every database backup (contract member_api.contact_keys,
# scale-ledger S78): the erasure run deletes a member's key and every copy of their contact, in the store or a backup,
# opens no more. A restore never brings this bucket back. No bucket policy (the CI ceiling refuses one): the member
# task's and the import's IAM policies read and create keys, and the erasure run's alone deletes one.

locals {
  contact_keys     = local.member_api.contact_keys
  contact_keys_url = "s3://${aws_s3_bucket.member_keys.id}/${local.contact_keys.prefix}"
  # Where a signed address of a member's document points: the staff console lets its screens show pictures from there.
  member_documents_origin = "https://${aws_s3_bucket.member_keys.bucket_regional_domain_name}"
}

resource "aws_s3_bucket" "member_keys" {
  bucket = local.contact_keys.bucket
  lifecycle {
    prevent_destroy = true
  }
}

resource "aws_s3_bucket_ownership_controls" "member_keys" {
  bucket = aws_s3_bucket.member_keys.id
  rule {
    object_ownership = "BucketOwnerEnforced"
  }
}

resource "aws_s3_bucket_public_access_block" "member_keys" {
  bucket                  = aws_s3_bucket.member_keys.id
  block_public_acls       = true
  block_public_policy     = true
  ignore_public_acls      = true
  restrict_public_buckets = true
}

# A key deleted by mistake is back for noncurrent_days; then its old version is gone.
resource "aws_s3_bucket_versioning" "member_keys" {
  bucket = aws_s3_bucket.member_keys.id
  versioning_configuration {
    status = "Enabled"
  }
}

resource "aws_s3_bucket_server_side_encryption_configuration" "member_keys" {
  bucket = aws_s3_bucket.member_keys.id
  rule {
    apply_server_side_encryption_by_default {
      sse_algorithm     = "aws:kms"
      kms_master_key_id = aws_kms_key.member_contact.arn
    }
    bucket_key_enabled = true
  }
}

resource "aws_s3_bucket_lifecycle_configuration" "member_keys" {
  bucket = aws_s3_bucket.member_keys.id
  rule {
    id     = "deleted-keys-go"
    status = "Enabled"
    filter {}
    noncurrent_version_expiration {
      noncurrent_days = local.contact_keys.noncurrent_days
    }
    expiration {
      expired_object_delete_marker = true
    }
    abort_incomplete_multipart_upload {
      days_after_initiation = 1
    }
  }
  depends_on = [aws_s3_bucket_versioning.member_keys]
}

# Read and create a member's key (and the member task a certificate's photo beside it), never rewrite or delete one:
# the member task's and the import's.
data "aws_iam_policy_document" "member_keys_use" {
  statement {
    sid       = "ReadAMembersKey"
    actions   = ["s3:GetObject"]
    resources = ["${aws_s3_bucket.member_keys.arn}/${local.contact_keys.prefix}*"]
  }
  # A missing key reads as 404, not 403, only with ListBucket (S3 GetObject's permissions).
  statement {
    sid       = "KnowAKeyIsMissing"
    actions   = ["s3:ListBucket"]
    resources = [aws_s3_bucket.member_keys.arn]
    condition {
      test     = "StringLike"
      variable = "s3:prefix"
      values   = ["${local.contact_keys.prefix}*"]
    }
  }
  statement {
    sid       = "CreateAMembersKey"
    actions   = ["s3:PutObject"]
    resources = ["${aws_s3_bucket.member_keys.arn}/${local.contact_keys.prefix}*"]
    condition {
      test     = "StringEquals"
      variable = "s3:if-none-match"
      values   = ["*"]
    }
  }
}

resource "aws_iam_role_policy" "member_api_keys" {
  name   = "member-keys"
  role   = aws_iam_role.member_api.id
  policy = data.aws_iam_policy_document.member_keys_use.json
}

# Gone with the import's token when the contract's member_import.active is false.
resource "aws_iam_role_policy" "member_import_keys" {
  count  = local.contract.member_import.active ? 1 : 0
  name   = "member-keys"
  role   = aws_iam_role.member_import.id
  policy = data.aws_iam_policy_document.member_keys_use.json
}

# The erasure run deletes a member's key (a delete marker; the old version expires noncurrent_days later), and a closed
# listing's paper alone once its days are past (privacy-retention ownership_document).
data "aws_iam_policy_document" "member_keys_shred" {
  statement {
    sid       = "DeleteALeftMembersKey"
    actions   = ["s3:DeleteObject"]
    resources = ["${aws_s3_bucket.member_keys.arn}/${local.contact_keys.prefix}*"]
  }
  # And every object kept beside it (a certificate's photo), which it finds by listing the member's prefix.
  statement {
    sid       = "ListALeftMembersObjects"
    actions   = ["s3:ListBucket"]
    resources = [aws_s3_bucket.member_keys.arn]
    condition {
      test     = "StringLike"
      variable = "s3:prefix"
      values   = ["${local.contact_keys.prefix}*"]
    }
  }
}

resource "aws_iam_role_policy" "privacy_erase_keys" {
  name   = "member-keys"
  role   = aws_iam_role.privacy_erase.id
  policy = data.aws_iam_policy_document.member_keys_shred.json
}

# The canary member's key alone (contract member_api.canary): a restore check's role attaches this to open the canary's
# contact in a restored copy (foundation-member-api check-canary), and reads no other member's key.
data "aws_iam_policy_document" "member_canary_read" {
  statement {
    sid       = "ReadTheCanarysKey"
    actions   = ["s3:GetObject"]
    resources = ["${aws_s3_bucket.member_keys.arn}/${local.contact_keys.prefix}${local.member_api.canary.member_id}"]
  }
}
