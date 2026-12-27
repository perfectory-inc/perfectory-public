# The account's CloudTrail trail (owner 2026-12-15, W136; contract trail): every management event, in every Region,
# into a bucket of its own, its log files validated (CloudTrail signs an hourly digest of them), so a change made in the
# account is on record beyond the 90 days of event history. The first copy of management events is free; the bucket is
# the cost, and its lifecycle rule bounds it. Data events are paid per event (0.10 USD per 100,000), so only the buckets
# that hold what members gave us have them: each read, write and delete of an object of recorded_buckets, and who made it.
#
# In this layer, not in a stack CI applies: the bucket needs a policy that lets CloudTrail write, which no CI role may
# set (the ceiling's NoSharingUserKeyOrTrust, the workload boundary's NoSharing), and a record that a CI role could stop
# or rewrite would not be one, so the guard (ai-node.tf NeverTheTrail) refuses every CI role a write to the trail or its
# bucket.

locals {
  trail        = local.contract.trail
  trail_arn    = "arn:aws:cloudtrail:${local.region}:${local.account}:trail/${local.trail.name}"
  trail_bucket = "arn:aws:s3:::${local.trail.bucket}"
  recorded_buckets = [
    local.contract.customer_photos.copy_bucket,
    local.contract.member_api.contact_keys.bucket,
    local.contract.member_api.inquiry.bucket,
    local.contract.member_api.papers.bucket,
  ]
}

resource "aws_s3_bucket" "trail" {
  bucket = local.trail.bucket
  lifecycle {
    prevent_destroy = true
  }
}

resource "aws_s3_bucket_ownership_controls" "trail" {
  bucket = aws_s3_bucket.trail.id
  rule {
    object_ownership = "BucketOwnerEnforced"
  }
}

resource "aws_s3_bucket_public_access_block" "trail" {
  bucket                  = aws_s3_bucket.trail.id
  block_public_acls       = true
  block_public_policy     = true
  ignore_public_acls      = true
  restrict_public_buckets = true
}

resource "aws_s3_bucket_versioning" "trail" {
  bucket = aws_s3_bucket.trail.id
  versioning_configuration {
    status = "Enabled"
  }
}

# SSE-S3: a KMS key would add a request charge to every log file CloudTrail writes and every read of one.
resource "aws_s3_bucket_server_side_encryption_configuration" "trail" {
  bucket = aws_s3_bucket.trail.id
  rule {
    apply_server_side_encryption_by_default {
      sse_algorithm = "AES256"
    }
  }
}

# A log file is removed after the contract's retention, an overwritten or deleted one's old version after 30 days. No
# transition: a log file is a few KB, and S3 charges each object's transition and a colder class's minimum size.
resource "aws_s3_bucket_lifecycle_configuration" "trail" {
  bucket = aws_s3_bucket.trail.id
  rule {
    id     = "retention"
    status = "Enabled"
    filter {}
    expiration {
      days = local.trail.retention_days
    }
    noncurrent_version_expiration {
      noncurrent_days = 30
    }
    abort_incomplete_multipart_upload {
      days_after_initiation = 1
    }
  }
  depends_on = [aws_s3_bucket_versioning.trail]
}

# CloudTrail's own bucket policy (CloudTrail user guide, "Amazon S3 bucket policy for CloudTrail"): it reads the bucket's
# ACL and writes under AWSLogs/<account>/, for this trail only (aws:SourceArn), and nothing reaches the bucket without TLS.
data "aws_iam_policy_document" "trail_bucket" {
  statement {
    sid       = "CloudTrailChecksTheAcl"
    actions   = ["s3:GetBucketAcl"]
    resources = [local.trail_bucket]
    principals {
      type        = "Service"
      identifiers = ["cloudtrail.amazonaws.com"]
    }
    condition {
      test     = "StringEquals"
      variable = "aws:SourceArn"
      values   = [local.trail_arn]
    }
  }
  statement {
    sid       = "CloudTrailWritesThisAccountsLogs"
    actions   = ["s3:PutObject"]
    resources = ["${local.trail_bucket}/AWSLogs/${local.account}/*"]
    principals {
      type        = "Service"
      identifiers = ["cloudtrail.amazonaws.com"]
    }
    condition {
      test     = "StringEquals"
      variable = "aws:SourceArn"
      values   = [local.trail_arn]
    }
  }
  statement {
    sid       = "OnlyOverTls"
    effect    = "Deny"
    actions   = ["s3:*"]
    resources = [local.trail_bucket, "${local.trail_bucket}/*"]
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

resource "aws_s3_bucket_policy" "trail" {
  bucket     = aws_s3_bucket.trail.id
  policy     = data.aws_iam_policy_document.trail_bucket.json
  depends_on = [aws_s3_bucket_public_access_block.trail]
}

resource "aws_cloudtrail" "management" {
  name                          = local.trail.name
  s3_bucket_name                = aws_s3_bucket.trail.id
  is_multi_region_trail         = true
  include_global_service_events = true
  enable_log_file_validation    = true
  enable_logging                = true
  event_selector {
    read_write_type           = "All"
    include_management_events = true
    data_resource {
      type   = "AWS::S3::Object"
      values = [for bucket in local.recorded_buckets : "arn:aws:s3:::${bucket}/"]
    }
  }
  depends_on = [aws_s3_bucket_policy.trail]
}
