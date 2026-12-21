# The work store (W140, contract collect.work_store): the S3 bucket a run hands its intermediate files through, from one
# step to the next, in the tasks' Region. R2 is on the internet, so a handoff kept there left AWS as egress and came back
# (2026-12-01..11: 373 GB of work/ handoffs, Cloudflare R2 analytics). No bucket policy (the CI may make
# none): only the lanes' run roles name it (collect.tf), each its own work/<source>/ prefixes.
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
# Only the handoffs' prefix expires: the data API's copy (data-api.tf) is kept until its lane replaces it. An upload a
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

# S3 from the private subnets without the NAT (gateway endpoints cost nothing, AWS PrivateLink pricing): the work store,
# and any other S3 call a task makes in the Region.
resource "aws_vpc_endpoint" "s3" {
  vpc_id            = aws_vpc.platform.id
  service_name      = "com.amazonaws.${local.contract.region}.s3"
  vpc_endpoint_type = "Gateway"
  route_table_ids   = [aws_route_table.private.id]
  tags = {
    Name = "${local.project}-s3"
  }
}
