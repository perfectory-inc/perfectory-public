# The work store (contract collect.work_store): the S3 bucket in the tasks' Region a run hands its intermediate files
# through, from one step to the next, and where the documents and the files the doors in this Region read are kept. R2 is on
# the internet: what a task writes there leaves AWS as egress. No bucket policy (the CI may make none): the lanes' run
# roles name it (collect.tf), each its own prefixes, and so do the readers' roles.
resource "aws_s3_bucket" "work" {
  bucket = local.contract.collect.work_store.bucket
}

resource "aws_s3_bucket_ownership_controls" "work" {
  bucket = aws_s3_bucket.work.id
  rule {
    object_ownership = "BucketOwnerEnforced"
  }
}

resource "aws_s3_bucket_public_access_block" "work" {
  bucket                  = aws_s3_bucket.work.id
  block_public_acls       = true
  block_public_policy     = true
  ignore_public_acls      = true
  restrict_public_buckets = true
}

resource "aws_s3_bucket_server_side_encryption_configuration" "work" {
  bucket = aws_s3_bucket.work.id
  rule {
    apply_server_side_encryption_by_default {
      sse_algorithm = "AES256"
    }
  }
}

# A handoff lives until its commit and its run's retries are over; S3's lifecycle removes it after the contract's days.
# Only the handoffs' prefix expires: what is served is kept until its lane replaces it. An upload a
# killed task never completed is aborted after its own days, anywhere in the bucket.
resource "aws_s3_bucket_lifecycle_configuration" "work" {
  bucket = aws_s3_bucket.work.id
  rule {
    id     = "handoffs-expire"
    status = "Enabled"
    filter {
      prefix = local.contract.collect.work_store.expiring_prefix
    }
    expiration {
      days = local.contract.collect.work_store.expire_days
    }
  }
  rule {
    id     = "uploads-abort"
    status = "Enabled"
    filter {}
    abort_incomplete_multipart_upload {
      days_after_initiation = local.contract.collect.work_store.abort_incomplete_multipart_days
    }
  }
}
