# What no merged change deletes for good, whichever role it goes through: the databases and what restores them, the
# secrets, the keys, and the two buckets that hold the only copy of what they hold. A stack's own guards
# (deletion_protection, prevent_destroy) are the same change's to lift; these are this layer's, so deleting one of these
# is a person's administrator SSO session, after this file. Two halves of one rule: `keep` is in the guard every CI role
# carries (ai-node.tf), `keep_workloads` in the boundary every role of the stacks carries (boundaries.tf), since a
# change could otherwise make a role that deletes and run it.
#
# An instance is held by its tag (contract ci.root.keep_tag), not its name: a tag follows a rename. RDS has no condition
# key for the backup retention or the deletion protection a ModifyDBInstance asks for (Service Authorization Reference:
# rds:BackupRetentionPeriod and rds:DeletionProtection are of the cluster group calls alone), so the CI roles may still
# change those two; infra/aws keep-alarm.tf tells it.

locals {
  keep_tag = "aws:ResourceTag/${local.ci.root.keep_tag}"
  # The members' data keys and the customers' photo copy, each named below with what it holds (the policy's size).
  keep_keys   = "arn:aws:s3:::${local.contract.member_api.contact_keys.bucket}"
  keep_photos = "arn:aws:s3:::${local.contract.customer_photos.copy_bucket}"
  keep_papers = "arn:aws:s3:::${local.contract.member_api.papers.bucket}"
  keep_tables = "arn:aws:s3:::${local.warehouse.bucket}"
  # AWS Backup's role (infra/aws-base backup.tf) ends its own copies: a restore test's instance, a monthly snapshot past its
  # life. Only AWS Backup assumes it: no CI role changes a trust (the ceiling) or remakes this role (below).
  backup_role = "arn:aws:iam::${local.account}:role/${local.contract.tags.project}-backup"
}

data "aws_iam_policy_document" "keep" {
  # The one database deletion of the pipeline is the snapshot it made before an earlier apply (scripts/deploy/aws-stack.py
  # SNAPSHOT_MARK): a snapshot cannot be renamed, so its name holds.
  statement {
    sid           = "NoDatabaseOrKeyIsDeleted"
    effect        = "Deny"
    actions       = ["kms:ScheduleKeyDeletion", "rds:DeleteDBCluster*", "rds:DeleteDBInstance*", "rds:DeleteDBSnapshot"]
    not_resources = ["arn:aws:rds:${local.region}:${local.account}:snapshot:*-pre-apply-*"]
  }
  statement {
    sid       = "TheKeepTagStays"
    effect    = "Deny"
    actions   = ["rds:AddTagsToResource", "rds:RemoveTagsFromResource"]
    resources = ["*"]
    condition {
      test     = "StringLike"
      variable = local.keep_tag
      values   = ["*"]
    }
    condition {
      test     = "ForAnyValue:StringEquals"
      variable = "aws:TagKeys"
      values   = [local.ci.root.keep_tag]
    }
  }
  statement {
    sid       = "TheBackupRoleIsNotRemade"
    effect    = "Deny"
    actions   = ["iam:DeleteRole"]
    resources = [local.backup_role]
  }
  statement {
    sid       = "ASecretKeepsItsRecovery"
    effect    = "Deny"
    actions   = ["secretsmanager:DeleteSecret"]
    resources = ["*"]
    condition {
      test     = "Bool"
      variable = "secretsmanager:ForceDeleteWithoutRecovery"
      values   = ["true"]
    }
  }
  # Zitadel's master key opens everything Zitadel encrypted and was made once (infra/aws identity.tf).
  statement {
    sid       = "TheMasterkeyIsNeverRewritten"
    effect    = "Deny"
    actions   = ["secretsmanager:DeleteSecret", "secretsmanager:PutSecretValue", "secretsmanager:UpdateSecret*"]
    resources = ["arn:aws:secretsmanager:${local.region}:${local.account}:secret:${local.contract.identity.secrets.masterkey}-*"]
  }
  # A bucket policy does not hold a lifecycle rule's deletions (S3 user guide), so the rule itself is held.
  statement {
    sid       = "TheKeptBucketsKeepTheirObjects"
    effect    = "Deny"
    actions   = ["s3:Delete*", "s3:PutBucketVersioning", "s3:PutLifecycleConfiguration"]
    resources = ["${local.keep_keys}*", "${local.keep_photos}*"]
  }
  # The members' papers: made here (tls-only.tf), closed to the public, without versions, so what was painted over is
  # nowhere. The member service and the erasure run delete a paper.
  statement {
    sid       = "ThePapersBucketStaysAsMade"
    effect    = "Deny"
    actions   = ["s3:DeleteBucket*", "s3:PutBucketPublicAccessBlock", "s3:PutBucketVersioning"]
    resources = [local.keep_papers]
  }
  # The tables' home (tables.tf): the lanes write its files and move its tables, a CI role deletes and changes none of it.
  statement {
    sid       = "TheTablesHomeStaysAsMade"
    effect    = "Deny"
    actions   = ["glue:*Delete*", "glue:Update*", "s3:Delete*", "s3:PutBucket*", "s3:PutLifecycleConfiguration"]
    resources = ["${local.keep_tables}*", "arn:aws:glue:${local.region}:${local.account}:database/*", "arn:aws:glue:${local.region}:${local.account}:table/*"]
  }
}

data "aws_iam_policy_document" "keep_workloads" {
  statement {
    sid       = "NoKeyOrBackupIsDeleted"
    effect    = "Deny"
    actions   = ["kms:ScheduleKeyDeletion", "rds:DeleteDBInstanceAutomatedBackup"]
    resources = ["*"]
  }
  statement {
    sid       = "AKeptDatabaseStays"
    effect    = "Deny"
    actions   = ["rds:AddTagsToResource", "rds:DeleteDB*", "rds:ModifyDB*", "rds:RemoveTagsFromResource"]
    resources = ["*"]
    condition {
      test     = "StringLike"
      variable = local.keep_tag
      values   = ["*"]
    }
    condition {
      test     = "ArnNotEquals"
      variable = "aws:PrincipalArn"
      values   = [local.backup_role]
    }
  }
  statement {
    sid       = "ASecretKeepsItsRecovery"
    effect    = "Deny"
    actions   = ["secretsmanager:DeleteSecret"]
    resources = ["*"]
    condition {
      test     = "Bool"
      variable = "secretsmanager:ForceDeleteWithoutRecovery"
      values   = ["true"]
    }
  }
  # The erasure run deletes a member's key and may delete a photo (member-keys-guard.tf says who); no role ends an old version.
  # The papers' bucket alone, not its objects: a painted or erased paper goes. A lane deletes a table's file, not its old
  # version, and a table, not the database that names them all.
  statement {
    sid       = "KeptVersionsStay"
    effect    = "Deny"
    actions   = ["glue:DeleteDatabase", "glue:UpdateDatabase", "s3:DeleteBucket*", "s3:DeleteObjectVersion", "s3:PutBucketPublicAccessBlock", "s3:PutBucketVersioning", "s3:PutLifecycleConfiguration"]
    resources = ["${local.keep_keys}*", "${local.keep_photos}*", "${local.keep_tables}*", local.keep_papers, "arn:aws:glue:${local.region}:${local.account}:database/*"]
  }
}
