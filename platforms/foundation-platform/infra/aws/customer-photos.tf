# The customers' listing photos' second copy (contract customer_photos): the lane customer_photo_copy copies every
# confirmed photo from R2 into this bucket. Versioned, so an overwrite or a delete leaves the old version for the
# contract's days. No bucket policy (the CI may make none): only the lane's run role names it (collect.tf), and it can
# list, read and add, never delete.
resource "aws_s3_bucket" "customer_photos" {
  bucket = local.contract.customer_photos.copy_bucket
}

resource "aws_s3_bucket_ownership_controls" "customer_photos" {
  bucket = aws_s3_bucket.customer_photos.id
  rule {
    object_ownership = "BucketOwnerEnforced"
  }
}

resource "aws_s3_bucket_public_access_block" "customer_photos" {
  bucket                  = aws_s3_bucket.customer_photos.id
  block_public_acls       = true
  block_public_policy     = true
  ignore_public_acls      = true
  restrict_public_buckets = true
}

resource "aws_s3_bucket_server_side_encryption_configuration" "customer_photos" {
  bucket = aws_s3_bucket.customer_photos.id
  rule {
    apply_server_side_encryption_by_default {
      sse_algorithm = "AES256"
    }
  }
}

resource "aws_s3_bucket_versioning" "customer_photos" {
  bucket = aws_s3_bucket.customer_photos.id
  versioning_configuration {
    status = "Enabled"
  }
}

resource "aws_s3_bucket_lifecycle_configuration" "customer_photos" {
  bucket = aws_s3_bucket.customer_photos.id
  rule {
    id     = "old-versions-expire"
    status = "Enabled"
    filter {}
    noncurrent_version_expiration {
      noncurrent_days = local.contract.customer_photos.noncurrent_days
    }
    # The mark a delete leaves, once no version stands behind it. No photo itself expires.
    expiration {
      expired_object_delete_marker = true
    }
    abort_incomplete_multipart_upload {
      days_after_initiation = local.contract.customer_photos.abort_incomplete_multipart_days
    }
  }
  # A lifecycle rule on a versioned bucket applies after versioning is on.
  depends_on = [aws_s3_bucket_versioning.customer_photos]
}
