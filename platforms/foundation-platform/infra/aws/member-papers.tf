# The members' papers (contract member_api.papers): pictures of their pages, their resident registration numbers painted
# over (services/foundation-member-api papers.rs). Without versions and outside every database backup, so what was painted
# over or deleted is nowhere. The fixed layer makes the bucket and holds it so (infra/aws-ci-root tls-only.tf, keep.tf):
# closed to the public, over TLS alone, no versions.
#   arriving/  what a member uploaded, until its pages are painted; what is left goes with the lifecycle.
#   waiting/   the pages of a paper staff are to paint, until they have or nobody needs it (erasure.rs NEEDED_NO_MORE).
#   kept/      painted pages.
#   said/      the photos members and agents sent each other in a conversation (conversation/photo.rs).

locals {
  papers     = local.member_api.papers
  papers_arn = "arn:aws:s3:::${local.papers.bucket}"
  papers_url = "s3://${local.papers.bucket}/${local.papers.prefix}"
  # Where a signed address of a paper's page points: the staff console lets its screens show pictures from there.
  member_documents_origin = "https://${local.papers.bucket}.s3.${local.contract.region}.amazonaws.com"
}

resource "aws_s3_bucket_ownership_controls" "member_papers" {
  bucket = local.papers.bucket
  rule {
    object_ownership = "BucketOwnerEnforced"
  }
}

resource "aws_s3_bucket_server_side_encryption_configuration" "member_papers" {
  bucket = local.papers.bucket
  rule {
    apply_server_side_encryption_by_default {
      sse_algorithm     = "aws:kms"
      kms_master_key_id = aws_kms_key.member_contact.arn
    }
    bucket_key_enabled = true
  }
}

resource "aws_s3_bucket_lifecycle_configuration" "member_papers" {
  bucket = local.papers.bucket
  rule {
    id     = "uploads-left-behind-go"
    status = "Enabled"
    filter {
      prefix = "${local.papers.prefix}arriving/"
    }
    expiration {
      days = local.papers.arriving_days
    }
  }
  rule {
    id     = "unfinished-uploads-go"
    status = "Enabled"
    filter {}
    abort_incomplete_multipart_upload {
      days_after_initiation = 1
    }
  }
}

# The member task keeps, reads and signs links to papers, and deletes only what is not painted yet.
data "aws_iam_policy_document" "member_papers_use" {
  statement {
    sid       = "KeepAndReadPapers"
    actions   = ["s3:GetObject", "s3:PutObject"]
    resources = ["${local.papers_arn}/${local.papers.prefix}*"]
  }
  statement {
    sid     = "DeleteWhatIsPainted"
    actions = ["s3:DeleteObject"]
    resources = [
      "${local.papers_arn}/${local.papers.prefix}arriving/*",
      "${local.papers_arn}/${local.papers.prefix}waiting/*",
    ]
  }
  # A paper's pages are found by its name, and a missing one reads as 404, not 403, only with ListBucket. A GetObject
  # names no s3:prefix, so a condition on it would refuse that.
  statement {
    sid       = "ListPapers"
    actions   = ["s3:ListBucket"]
    resources = [local.papers_arn]
  }
}

resource "aws_iam_role_policy" "member_api_papers" {
  name   = "member-papers"
  role   = aws_iam_role.member_api.id
  policy = data.aws_iam_policy_document.member_papers_use.json
}

# The import keeps the old members' documents painted, and nothing as it was.
data "aws_iam_policy_document" "member_papers_import" {
  statement {
    sid     = "KeepPaintedPapers"
    actions = ["s3:PutObject"]
    resources = [
      "${local.papers_arn}/${local.papers.prefix}waiting/*",
      "${local.papers_arn}/${local.papers.prefix}kept/*",
    ]
  }
}

resource "aws_iam_role_policy" "member_import_papers" {
  count  = local.contract.member_import.active ? 1 : 0
  name   = "member-papers"
  role   = aws_iam_role.member_import.id
  policy = data.aws_iam_policy_document.member_papers_import.json
}

# The erasure run deletes an erased member's papers and each paper past its days (privacy-retention ownership_document).
data "aws_iam_policy_document" "member_papers_erase" {
  statement {
    sid       = "DeletePapers"
    actions   = ["s3:DeleteObject"]
    resources = ["${local.papers_arn}/${local.papers.prefix}*"]
  }
  statement {
    sid       = "ListPapers"
    actions   = ["s3:ListBucket"]
    resources = [local.papers_arn]
    condition {
      test     = "StringLike"
      variable = "s3:prefix"
      values   = ["${local.papers.prefix}*"]
    }
  }
}

resource "aws_iam_role_policy" "privacy_erase_papers" {
  name   = "member-papers"
  role   = aws_iam_role.privacy_erase.id
  policy = data.aws_iam_policy_document.member_papers_erase.json
}
