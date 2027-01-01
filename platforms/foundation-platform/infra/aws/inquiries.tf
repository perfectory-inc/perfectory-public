# Customers' mail to the inquiry address (contract member_api.inquiry): SES receives it, scans it and writes it as it came
# into this private bucket, the only copy, which the member task lists and reads for the console's inbox
# (services/foundation-member-api src/inquiry.rs). The lifecycle deletes a mail once its retention ends; the bucket is not
# versioned, so nothing of it stays. Its policy is the fixed layer's (infra/aws-ci-root): SES writes as a role of its own.
# Receiving waits for the address and its zone; infra/identity-edge inquiries.tf keeps the domain's identity and MX.

locals {
  inquiry           = local.member_api.inquiry
  inquiry_domain    = try(split("@", local.inquiry.address)[1], "")
  inquiry_receiving = contains(keys(local.contract.ci.cloudflare.zones), local.inquiry_domain)
  inquiry_name      = "${local.project}-inquiries"
  inquiry_days      = one([for kind in jsondecode(file("${path.module}/../../config/privacy-retention.contract.json")).kinds : kind.days if contains(kind.stores, "s3.inquiry_mail")])
}

resource "aws_s3_bucket" "inquiries" {
  bucket = local.inquiry.bucket
  lifecycle {
    prevent_destroy = true
  }
}

resource "aws_s3_bucket_ownership_controls" "inquiries" {
  bucket = aws_s3_bucket.inquiries.id
  rule {
    object_ownership = "BucketOwnerEnforced"
  }
}

resource "aws_s3_bucket_public_access_block" "inquiries" {
  bucket                  = aws_s3_bucket.inquiries.id
  block_public_acls       = true
  block_public_policy     = true
  ignore_public_acls      = true
  restrict_public_buckets = true
}

resource "aws_s3_bucket_server_side_encryption_configuration" "inquiries" {
  bucket = aws_s3_bucket.inquiries.id
  rule {
    apply_server_side_encryption_by_default {
      sse_algorithm = "AES256"
    }
  }
}

resource "aws_s3_bucket_lifecycle_configuration" "inquiries" {
  bucket = aws_s3_bucket.inquiries.id
  rule {
    id     = "mails-past-their-retention-go"
    status = "Enabled"
    filter {}
    expiration {
      days = local.inquiry_days
    }
    abort_incomplete_multipart_upload {
      days_after_initiation = 1
    }
  }
}

data "aws_iam_policy_document" "member_api_inquiries" {
  statement {
    sid       = "ReadAnInquiry"
    actions   = ["s3:GetObject"]
    resources = ["${aws_s3_bucket.inquiries.arn}/${local.inquiry.prefix}*"]
  }
  statement {
    sid       = "ListTheInquiries"
    actions   = ["s3:ListBucket"]
    resources = [aws_s3_bucket.inquiries.arn]
    condition {
      test     = "StringLike"
      variable = "s3:prefix"
      values   = ["${local.inquiry.prefix}*"]
    }
  }
}

resource "aws_iam_role_policy" "member_api_inquiries" {
  name   = "inquiries"
  role   = aws_iam_role.member_api.id
  policy = data.aws_iam_policy_document.member_api_inquiries.json
}

data "aws_iam_policy_document" "inquiry_receiver_assume" {
  statement {
    actions = ["sts:AssumeRole"]
    principals {
      type        = "Service"
      identifiers = ["ses.amazonaws.com"]
    }
    condition {
      test     = "StringEquals"
      variable = "aws:SourceAccount"
      values   = [local.contract.account.id]
    }
    condition {
      test     = "StringEquals"
      variable = "aws:SourceArn"
      values   = ["arn:aws:ses:${local.contract.region}:${local.contract.account.id}:receipt-rule-set/${local.inquiry_name}:receipt-rule/${local.inquiry_name}"]
    }
  }
}

resource "aws_iam_role" "inquiry_receiver" {
  count                = local.inquiry_receiving ? 1 : 0
  name                 = "${local.project}-inquiry-receiver"
  assume_role_policy   = data.aws_iam_policy_document.inquiry_receiver_assume.json
  permissions_boundary = local.workload_boundary
}

data "aws_iam_policy_document" "inquiry_receiver" {
  statement {
    sid       = "KeepAReceivedMail"
    actions   = ["s3:PutObject"]
    resources = ["${aws_s3_bucket.inquiries.arn}/${local.inquiry.prefix}*"]
  }
}

resource "aws_iam_role_policy" "inquiry_receiver" {
  count  = local.inquiry_receiving ? 1 : 0
  name   = "inquiries"
  role   = aws_iam_role.inquiry_receiver[0].id
  policy = data.aws_iam_policy_document.inquiry_receiver.json
}

resource "aws_ses_receipt_rule_set" "inquiries" {
  count         = local.inquiry_receiving ? 1 : 0
  rule_set_name = local.inquiry_name
}

resource "aws_ses_active_receipt_rule_set" "inquiries" {
  count         = local.inquiry_receiving ? 1 : 0
  rule_set_name = aws_ses_receipt_rule_set.inquiries[0].rule_set_name
}

resource "aws_ses_receipt_rule" "inquiries" {
  count         = local.inquiry_receiving ? 1 : 0
  name          = local.inquiry_name
  rule_set_name = aws_ses_receipt_rule_set.inquiries[0].rule_set_name
  recipients    = [local.inquiry.address]
  enabled       = true
  scan_enabled  = true
  s3_action {
    position          = 1
    bucket_name       = aws_s3_bucket.inquiries.id
    object_key_prefix = local.inquiry.prefix
    iam_role_arn      = aws_iam_role.inquiry_receiver[0].arn
  }
  depends_on = [aws_iam_role_policy.inquiry_receiver]
}
