# The audit chain on AWS (root ADR-0642): the bucket the GitHub events wait in, the witness key, and the two run roles,
# under the run path Dagster may pass (dagster.tf), as the outbox relay's (outbox.tf). Made dark: no asset runs until
# the contract's audit.enabled (the audit tables come to RDS in W130's staff-plane window).

# The GitHub events (merged pull requests and aws-apply runs) the workflow audit-events writes as the apply role and
# audit/import reads. Inputs, not the record: the chain (audit.event) is the record and its digests are witnessed. Kept
# versioned so a rewritten object keeps its first version; no bucket policy (the CI may make none, root ADR-0627 §4):
# only the apply role's and the import role's IAM policies name it.
#
# Imported, not created: the first apply (2026-12-09 00:40) made it, but its HeadBucket wait was refused (the CI roles'
# s3:ListBucket on it came in #2131) and the state never held it, so every apply after it was refused 409
# BucketAlreadyOwnedByYou. Once in the state the import plans nothing.
import {
  to = aws_s3_bucket.audit
  id = local.contract.audit.bucket
}

resource "aws_s3_bucket" "audit" {
  bucket = local.contract.audit.bucket
  lifecycle {
    prevent_destroy = true
  }
}

resource "aws_s3_bucket_ownership_controls" "audit" {
  bucket = aws_s3_bucket.audit.id
  rule {
    object_ownership = "BucketOwnerEnforced"
  }
}

resource "aws_s3_bucket_public_access_block" "audit" {
  bucket                  = aws_s3_bucket.audit.id
  block_public_acls       = true
  block_public_policy     = true
  ignore_public_acls      = true
  restrict_public_buckets = true
}

resource "aws_s3_bucket_versioning" "audit" {
  bucket = aws_s3_bucket.audit.id
  versioning_configuration {
    status = "Enabled"
  }
}

resource "aws_s3_bucket_server_side_encryption_configuration" "audit" {
  bucket = aws_s3_bucket.audit.id
  rule {
    apply_server_side_encryption_by_default {
      sse_algorithm = "AES256"
    }
  }
}

# The witness key (root ADR-0642 §3, replacing root's key file on the host, root ADR-0584 §2): an asymmetric P-256
# signing key whose private half never leaves KMS. cosign signs with it through its awskms:// provider. An asymmetric
# key has no automatic rotation (KMS supports it only for symmetric encryption keys); a new key is a new alias target,
# and the old public key stays declared for the bundles it signed.
data "aws_iam_policy_document" "audit_witness_key" {
  statement {
    sid = "TheAccountAdministersTheKey"
    actions = [
      "kms:CancelKeyDeletion",
      "kms:CreateAlias",
      "kms:DeleteAlias",
      "kms:Describe*",
      "kms:DisableKey",
      "kms:EnableKey",
      "kms:Get*",
      "kms:List*",
      "kms:PutKeyPolicy",
      "kms:RevokeGrant",
      "kms:ScheduleKeyDeletion",
      "kms:TagResource",
      "kms:UntagResource",
      "kms:UpdateAlias",
      "kms:UpdateKeyDescription",
    ]
    resources = ["*"]
    principals {
      type        = "AWS"
      identifiers = ["arn:aws:iam::${local.contract.account.id}:root"]
    }
  }
  # Only the digest's run role signs (sigstore pkg/signature/kms/aws v1.10.8 client.go: DescribeKey, GetPublicKey, Sign).
  statement {
    sid       = "TheDigestSigns"
    actions   = ["kms:DescribeKey", "kms:GetPublicKey", "kms:Sign"]
    resources = ["*"]
    principals {
      type        = "AWS"
      identifiers = ["*"]
    }
    condition {
      test     = "ArnEquals"
      variable = "aws:PrincipalArn"
      values   = ["arn:aws:iam::${local.contract.account.id}:role${local.contract.ecs.run_role_path}${local.project}-${local.contract.audit.digest.role}"]
    }
  }
}

resource "aws_kms_key" "audit_witness" {
  description              = "The audit chain's witness key: signs each hourly digest's hash for the public Rekor log (root ADR-0642)."
  key_usage                = "SIGN_VERIFY"
  customer_master_key_spec = local.contract.audit.witness_key_spec
  enable_key_rotation      = false
  deletion_window_in_days  = 30
  policy                   = data.aws_iam_policy_document.audit_witness_key.json
}

resource "aws_kms_alias" "audit_witness" {
  name          = local.contract.audit.witness_key_alias
  target_key_id = aws_kms_key.audit_witness.key_id
}

resource "aws_iam_role" "audit_import" {
  name                 = "${local.project}-${local.contract.audit.import.role}"
  path                 = local.contract.ecs.run_role_path
  assume_role_policy   = data.aws_iam_policy_document.ecs_tasks_assume.json
  permissions_boundary = local.workload_boundary
}

data "aws_iam_policy_document" "audit_import" {
  statement {
    sid       = "ReadTheDatabaseRole"
    actions   = ["secretsmanager:GetSecretValue"]
    resources = [aws_secretsmanager_secret.foundation_audit_importer.arn]
  }
  # CloudTrail's event history has no resource-level permission (Service Authorization Reference, AWS CloudTrail).
  statement {
    sid       = "ReadTheEventHistory"
    actions   = ["cloudtrail:LookupEvents"]
    resources = ["*"]
  }
  statement {
    sid       = "ListTheGithubEvents"
    actions   = ["s3:ListBucket"]
    resources = [aws_s3_bucket.audit.arn]
    condition {
      test     = "StringLike"
      variable = "s3:prefix"
      values   = ["${local.contract.audit.github_prefix}*"]
    }
  }
  statement {
    sid       = "ReadTheGithubEvents"
    actions   = ["s3:GetObject"]
    resources = ["${aws_s3_bucket.audit.arn}/${local.contract.audit.github_prefix}*"]
  }
}

resource "aws_iam_role_policy" "audit_import" {
  name   = "audit-import"
  role   = aws_iam_role.audit_import.id
  policy = data.aws_iam_policy_document.audit_import.json
}

resource "aws_iam_role" "audit_digest" {
  name                 = "${local.project}-${local.contract.audit.digest.role}"
  path                 = local.contract.ecs.run_role_path
  assume_role_policy   = data.aws_iam_policy_document.ecs_tasks_assume.json
  permissions_boundary = local.workload_boundary
}

data "aws_iam_policy_document" "audit_digest" {
  statement {
    sid       = "ReadTheDatabaseRole"
    actions   = ["secretsmanager:GetSecretValue"]
    resources = [aws_secretsmanager_secret.foundation_audit_importer.arn]
  }
  statement {
    sid       = "SignWithTheWitnessKey"
    actions   = ["kms:DescribeKey", "kms:GetPublicKey", "kms:Sign"]
    resources = [aws_kms_key.audit_witness.arn]
  }
}

resource "aws_iam_role_policy" "audit_digest" {
  name   = "audit-digest"
  role   = aws_iam_role.audit_digest.id
  policy = data.aws_iam_policy_document.audit_digest.json
}
