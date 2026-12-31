# The audit chain on AWS: the bucket the GitHub events wait in and the record's copy stays in, and the two run roles,
# under the run path Dagster may pass (dagster.tf), as the source delivery read's (source-delivery.tf). Made dark: no asset runs until
# the contract's audit.enabled (the audit tables come to RDS in W130's staff-plane window).

# The GitHub events (merged pull requests and aws-apply runs) the workflow audit-events writes as the apply role and
# audit/import reads: inputs, not the record. The chain (audit.event) is the record, and its copy is here too. Kept
# versioned so a rewritten object keeps its first version; no bucket policy (the CI may make none):
# only the apply role's and the import role's IAM policies name it.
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

# On, with no rule for the bucket: each object of the record's copy (contract audit.copy) is locked as it is written, and
# nothing else here is.
resource "aws_s3_bucket_object_lock_configuration" "audit" {
  bucket              = aws_s3_bucket.audit.id
  object_lock_enabled = "Enabled"
  depends_on          = [aws_s3_bucket_versioning.audit]
}

resource "aws_s3_bucket_server_side_encryption_configuration" "audit" {
  bucket = aws_s3_bucket.audit.id
  rule {
    apply_server_side_encryption_by_default {
      sse_algorithm = "AES256"
    }
  }
}

# The key that signed each digest before the record had its copy. No CI role deletes a key (infra/aws-ci-root keep.tf), so
# this layer lets go of it, and a person's administrator session schedules its deletion.
removed {
  from = aws_kms_key.audit_witness
  lifecycle {
    destroy = false
  }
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
    sid       = "ListTheCopy"
    actions   = ["s3:ListBucketVersions"]
    resources = [aws_s3_bucket.audit.arn]
    condition {
      test     = "StringLike"
      variable = "s3:prefix"
      values   = ["${local.contract.audit.copy.prefix}*"]
    }
  }
  statement {
    sid       = "AddToTheCopy"
    actions   = ["s3:PutObject"]
    resources = ["${aws_s3_bucket.audit.arn}/${local.contract.audit.copy.prefix}*"]
    condition {
      test     = "Null"
      variable = "s3:if-none-match"
      values   = ["false"]
    }
  }
  statement {
    sid       = "LockWhatItAdds"
    actions   = ["s3:PutObjectRetention"]
    resources = ["${aws_s3_bucket.audit.arn}/${local.contract.audit.copy.prefix}*"]
  }
}

resource "aws_iam_role_policy" "audit_digest" {
  name   = "audit-digest"
  role   = aws_iam_role.audit_digest.id
  policy = data.aws_iam_policy_document.audit_digest.json
}
