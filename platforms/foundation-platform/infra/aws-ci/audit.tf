# The audit chain's GitHub events' writer (root ADR-0642 §2 and its 2026-12-09 addendum; contract ci.audit): the
# workflow audit-events, in its own GitHub environment on main, lists the bucket's GitHub prefix and adds what it lacks.
# The role is the fixed layer's (infra/aws-ci-root roles.tf); this is all it may do.

data "aws_iam_policy_document" "audit" {
  statement {
    sid       = "ListTheGithubEvents"
    actions   = ["s3:ListBucket"]
    resources = [local.audit_bucket]
    condition {
      test     = "StringLike"
      variable = "s3:prefix"
      values   = ["${local.contract.audit.github_prefix}*"]
    }
  }
  # Create-only: a write without If-None-Match is refused, so no run rewrites an event it wrote (S3 User Guide,
  # "Enforce conditional writes": the s3:if-none-match condition key). No delete, no lifecycle, no bucket setting.
  statement {
    sid       = "AddTheGithubEvents"
    actions   = ["s3:PutObject"]
    resources = ["${local.audit_bucket}/${local.contract.audit.github_prefix}*"]
    condition {
      test     = "Null"
      variable = "s3:if-none-match"
      values   = ["false"]
    }
  }
}

resource "aws_iam_role_policy" "audit" {
  name   = "audit"
  role   = local.ci.audit.role
  policy = data.aws_iam_policy_document.audit.json
}
