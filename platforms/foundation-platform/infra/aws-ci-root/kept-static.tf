# The web's static files of the releases a window may still have open (contract gongzzang_app.kept_static): made here,
# as the members' papers' bucket (tls-only.tf), because the front reads it by a bucket policy, which no CI role may set.
# CloudFront signs its question as the distribution that asks, so only this account's distributions read it, and only
# below the prefix. aws-apply's own role puts the files (infra/aws-ci apply.tf KeepTheWebsStaticFiles).

locals {
  kept_static = local.contract.gongzzang_app.kept_static
}

resource "aws_s3_bucket" "kept_static" {
  bucket = local.kept_static.bucket
}

resource "aws_s3_bucket_public_access_block" "kept_static" {
  bucket                  = aws_s3_bucket.kept_static.id
  block_public_acls       = true
  block_public_policy     = true
  ignore_public_acls      = true
  restrict_public_buckets = true
}

resource "aws_s3_bucket_lifecycle_configuration" "kept_static" {
  bucket = aws_s3_bucket.kept_static.id
  rule {
    id     = "files-of-older-releases-go"
    status = "Enabled"
    filter {}
    expiration {
      days = local.kept_static.days
    }
    abort_incomplete_multipart_upload {
      days_after_initiation = 1
    }
  }
}

data "aws_iam_policy_document" "kept_static" {
  statement {
    sid       = "TheFrontReadsTheFiles"
    actions   = ["s3:GetObject"]
    resources = ["${aws_s3_bucket.kept_static.arn}/${local.kept_static.prefix}*"]
    principals {
      type        = "Service"
      identifiers = ["cloudfront.amazonaws.com"]
    }
    condition {
      test     = "ArnLike"
      variable = "aws:SourceArn"
      values   = ["arn:aws:cloudfront::${local.account}:distribution/*"]
    }
  }
  statement {
    sid       = "TlsOnly"
    effect    = "Deny"
    actions   = ["s3:*"]
    resources = [aws_s3_bucket.kept_static.arn, "${aws_s3_bucket.kept_static.arn}/*"]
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

resource "aws_s3_bucket_policy" "kept_static" {
  bucket     = aws_s3_bucket.kept_static.id
  policy     = data.aws_iam_policy_document.kept_static.json
  depends_on = [aws_s3_bucket_public_access_block.kept_static]
}
