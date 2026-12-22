# The members' data keys (infra/aws member-keys.tf, contract member_api.contact_keys): deleting one is erasing that member,
# so only the erasure run does it. The CI ceiling refuses a CI role any bucket policy, so this one is the fixed layer's
# and no merged change of a CI stack can loosen it; IAM alone would let any role a stack grants s3:DeleteObject delete a
# key. A key deleted by the erasure run stays as an old version for noncurrent_days, then the lifecycle removes it.

locals {
  member_keys_bucket = "arn:aws:s3:::${local.contract.member_api.contact_keys.bucket}"
  privacy_erase_role = "arn:aws:iam::${local.account}:role${local.contract.ecs.run_role_path}${local.contract.tags.project}-${local.contract.privacy.erase.role}"
}

data "aws_iam_policy_document" "member_keys_guard" {
  statement {
    sid       = "OnlyTheErasureRunDeletesAKey"
    effect    = "Deny"
    actions   = ["s3:DeleteObject"]
    resources = ["${local.member_keys_bucket}/*"]
    principals {
      type        = "*"
      identifiers = ["*"]
    }
    condition {
      test     = "ArnNotEquals"
      variable = "aws:PrincipalArn"
      values   = [local.privacy_erase_role]
    }
  }
  statement {
    sid       = "NoKeyVersionOrTheBucketGoesByHand"
    effect    = "Deny"
    actions   = ["s3:DeleteObjectVersion", "s3:DeleteBucket"]
    resources = [local.member_keys_bucket, "${local.member_keys_bucket}/*"]
    principals {
      type        = "*"
      identifiers = ["*"]
    }
  }
  statement {
    sid       = "TlsOnly"
    effect    = "Deny"
    actions   = ["s3:*"]
    resources = [local.member_keys_bucket, "${local.member_keys_bucket}/*"]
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

resource "aws_s3_bucket_policy" "member_keys_guard" {
  bucket = local.contract.member_api.contact_keys.bucket
  policy = data.aws_iam_policy_document.member_keys_guard.json
}
