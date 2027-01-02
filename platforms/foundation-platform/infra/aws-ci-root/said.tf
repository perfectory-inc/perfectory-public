# The record of what people said to production and of which release it was moved to (contract says): a bucket nothing is
# taken out of. Here and not in a stack CI applies, as the trail (trail.tf), because a record its writers could change
# would not be one. Governance, never compliance: what must go can go, by the one role below.

locals {
  says         = local.contract.says
  said_bucket  = "arn:aws:s3:::${local.says.bucket}"
  lifts_role   = "arn:aws:iam::${local.account}:role${local.ci.root.path}${local.says.lifts_role}"
  lifts_a_lock = ["s3:BypassGovernanceRetention", "s3:DeleteObject", "s3:DeleteObjectVersion", "s3:PutObjectRetention"]
  # Who writes what: a word's machine what was said, the platform's apply which release it moves production to, which a
  # person's own apply does as well. A record another could add would be `back`'s to believe. The machines by the name all
  # of them have, not word by word: only main's apply makes one, and each new word would ask for a person's apply here.
  said_writers = {
    (local.says.prefix)       = ["arn:aws:iam::${local.account}:role/${local.says.launcher}-*-launcher"]
    (local.says.moves_prefix) = concat(["arn:aws:iam::${local.account}:role${local.ci.path}${local.ci.apply.role}"], local.people)
  }
}

resource "aws_s3_bucket" "said" {
  bucket              = local.says.bucket
  object_lock_enabled = true
  lifecycle {
    prevent_destroy = true
  }
}

resource "aws_s3_bucket_public_access_block" "said" {
  bucket                  = aws_s3_bucket.said.id
  block_public_acls       = true
  block_public_policy     = true
  ignore_public_acls      = true
  restrict_public_buckets = true
}

resource "aws_s3_bucket_versioning" "said" {
  bucket = aws_s3_bucket.said.id
  versioning_configuration {
    status = "Enabled"
  }
}

resource "aws_s3_bucket_object_lock_configuration" "said" {
  bucket = aws_s3_bucket.said.id
  rule {
    default_retention {
      mode = "GOVERNANCE"
      days = local.says.keep_days
    }
  }
  depends_on = [aws_s3_bucket_versioning.said]
}

# A record goes when its lock does.
resource "aws_s3_bucket_lifecycle_configuration" "said" {
  bucket = aws_s3_bucket.said.id
  rule {
    id     = "retention"
    status = "Enabled"
    filter {}
    expiration {
      days = local.says.keep_days
    }
    noncurrent_version_expiration {
      noncurrent_days = 30
    }
    abort_incomplete_multipart_upload {
      days_after_initiation = 1
    }
  }
  depends_on = [aws_s3_bucket_versioning.said]
}

# Whatever a role's own policies allow: a name is written once and by who writes its kind, only the role below deletes or
# unlocks, and only a person sets anything of the bucket, this policy first: who could drop it would be past the rest.
data "aws_iam_policy_document" "said" {
  statement {
    sid       = "ANameIsWrittenOnce"
    effect    = "Deny"
    actions   = ["s3:PutObject"]
    resources = ["${local.said_bucket}/*"]
    principals {
      type        = "*"
      identifiers = ["*"]
    }
    condition {
      test     = "Null"
      variable = "s3:if-none-match"
      values   = ["true"]
    }
  }
  dynamic "statement" {
    for_each = local.said_writers
    content {
      sid       = "OnlyItsWritersWrite${title(trim(statement.key, "/"))}"
      effect    = "Deny"
      actions   = ["s3:PutObject"]
      resources = ["${local.said_bucket}/${statement.key}*"]
      principals {
        type        = "*"
        identifiers = ["*"]
      }
      condition {
        test     = "ArnNotLike"
        variable = "aws:PrincipalArn"
        values   = statement.value
      }
    }
  }
  # A replica is written by s3:ReplicateObject, which neither of the two above sees.
  statement {
    sid       = "NothingIsReplicatedIn"
    effect    = "Deny"
    actions   = ["s3:Replicate*"]
    resources = ["${local.said_bucket}/*"]
    principals {
      type        = "*"
      identifiers = ["*"]
    }
  }
  statement {
    sid       = "OnlyAPersonSetsTheBucket"
    effect    = "Deny"
    actions   = ["s3:DeleteBucket*", "s3:PutBucket*", "s3:PutEncryptionConfiguration", "s3:PutLifecycleConfiguration", "s3:PutReplicationConfiguration"]
    resources = [local.said_bucket]
    principals {
      type        = "*"
      identifiers = ["*"]
    }
    condition {
      test     = "ArnNotLike"
      variable = "aws:PrincipalArn"
      values   = local.people
    }
  }
  statement {
    sid       = "OneRoleEndsARecord"
    effect    = "Deny"
    actions   = local.lifts_a_lock
    resources = ["${local.said_bucket}/*"]
    principals {
      type        = "*"
      identifiers = ["*"]
    }
    condition {
      test     = "ArnNotEquals"
      variable = "aws:PrincipalArn"
      values   = [local.lifts_role]
    }
  }
  statement {
    sid       = "TlsOnly"
    effect    = "Deny"
    actions   = ["s3:*"]
    resources = [local.said_bucket, "${local.said_bucket}/*"]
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

resource "aws_s3_bucket_policy" "said" {
  bucket     = aws_s3_bucket.said.id
  policy     = data.aws_iam_policy_document.said.json
  depends_on = [aws_s3_bucket_public_access_block.said]
}

# Who ends a record before its days: a person of the account, by assuming this role for it, which the trail keeps. No
# workload and no CI role may assume it (boundaries.tf NoCiRole, NeverTheRoot).
data "aws_iam_policy_document" "records_lift_trust" {
  statement {
    actions = ["sts:AssumeRole"]
    principals {
      type        = "AWS"
      identifiers = ["arn:aws:iam::${local.account}:root"]
    }
    condition {
      test     = "ArnLike"
      variable = "aws:PrincipalArn"
      values   = local.people
    }
  }
}

resource "aws_iam_role" "records_lift" {
  name                 = local.says.lifts_role
  path                 = local.ci.root.path
  description          = "Assumed by a person of the account to end a record of what was said to production before its days (contract says)."
  assume_role_policy   = data.aws_iam_policy_document.records_lift_trust.json
  permissions_boundary = aws_iam_policy.workload_boundary.arn
}

data "aws_iam_policy_document" "records_lift" {
  statement {
    sid       = "EndARecord"
    actions   = concat(local.lifts_a_lock, ["s3:GetObject", "s3:GetObjectVersion", "s3:GetObjectRetention"])
    resources = ["${local.said_bucket}/*"]
  }
  statement {
    sid       = "FindIt"
    actions   = ["s3:ListBucket", "s3:ListBucketVersions"]
    resources = [local.said_bucket]
  }
}

resource "aws_iam_policy" "records_lift" {
  name        = "${trim(local.ci.root.path, "/")}-records-lift"
  path        = local.ci.root.path
  description = "Ends a record of what was said to production before its days (contract says)."
  policy      = data.aws_iam_policy_document.records_lift.json
}

resource "aws_iam_role_policy_attachment" "records_lift" {
  role       = aws_iam_role.records_lift.name
  policy_arn = aws_iam_policy.records_lift.arn
}

# The door of every day: one workflow of the private repository on its main (the trust of the checks' role, check.tf, held
# to that one file), which starts a word's machine and reads how it went. Not the checks' role, which only reads.
data "aws_iam_policy_document" "say_trust" {
  statement {
    actions = ["sts:AssumeRoleWithWebIdentity"]
    principals {
      type        = "Federated"
      identifiers = [aws_iam_openid_connect_provider.github.arn]
    }
    condition {
      test     = "StringEquals"
      variable = "${local.ci.oidc.issuer}:aud"
      values   = [local.ci.oidc.audience]
    }
    condition {
      test     = "StringEquals"
      variable = "${local.ci.oidc.issuer}:sub"
      values   = [local.check_subject]
    }
    condition {
      test     = "StringEquals"
      variable = "${local.ci.oidc.issuer}:job_workflow_ref"
      values   = ["${local.ci.check.repository.full_name}/${local.says.door.workflow}@${local.ci.check.ref}"]
    }
  }
}

resource "aws_iam_role" "say" {
  name                 = local.says.door.role
  path                 = local.ci.root.path
  description          = "Assumed by ${local.says.door.workflow} on main of ${local.ci.check.repository.full_name}: says a declared word to production (contract says)."
  assume_role_policy   = data.aws_iam_policy_document.say_trust.json
  max_session_duration = local.says.door.session_minutes * 60
  permissions_boundary = aws_iam_policy.workload_boundary.arn
}

data "aws_iam_policy_document" "say" {
  statement {
    sid       = "SayAWord"
    actions   = ["states:StartExecution"]
    resources = ["arn:aws:states:${local.region}:${local.account}:stateMachine:${local.says.launcher}-*"]
  }
  statement {
    sid       = "ReadHowItWent"
    actions   = ["states:DescribeExecution"]
    resources = ["arn:aws:states:${local.region}:${local.account}:execution:${local.says.launcher}-*"]
  }
}

resource "aws_iam_policy" "say" {
  name        = "${trim(local.ci.root.path, "/")}-say"
  path        = local.ci.root.path
  description = "Says a declared word to production and reads how it went (contract says)."
  policy      = data.aws_iam_policy_document.say.json
}

resource "aws_iam_role_policy_attachment" "say" {
  role       = aws_iam_role.say.name
  policy_arn = aws_iam_policy.say.arn
}
