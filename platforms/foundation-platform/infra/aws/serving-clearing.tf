# The role of the run that takes away the files customers read from that no edition names any more (orchestration
# serving_clearing.py), under the run path Dagster may pass (dagster.tf). What it can delete is a dataset's file or list:
# not the pointer that says which stay, and nothing else that lies under serving/.

resource "aws_iam_role" "serving_clearing" {
  name                 = "${local.project}-${local.contract.serving_clearing.role}"
  path                 = local.contract.ecs.run_role_path
  assume_role_policy   = data.aws_iam_policy_document.ecs_tasks_assume.json
  permissions_boundary = local.workload_boundary
}

data "aws_iam_policy_document" "serving_clearing" {
  statement {
    sid       = "ListWhatLiesThere"
    actions   = ["s3:ListBucket"]
    resources = [aws_s3_bucket.work.arn]
    condition {
      test     = "StringLike"
      variable = "s3:prefix"
      values   = ["serving/*"]
    }
  }
  statement {
    sid       = "ReadWhatStays"
    actions   = ["s3:GetObject"]
    resources = ["${aws_s3_bucket.work.arn}/serving/*"]
  }
  statement {
    sid       = "MoveThePointer"
    actions   = ["s3:PutObject"]
    resources = ["${aws_s3_bucket.work.arn}/serving/edition.json"]
  }
  statement {
    sid     = "TakeAwayFilesAndLists"
    actions = ["s3:DeleteObject"]
    resources = [
      "${aws_s3_bucket.work.arn}/serving/*/files/*",
      "${aws_s3_bucket.work.arn}/serving/*/lists/*",
    ]
  }
}

resource "aws_iam_role_policy" "serving_clearing" {
  name   = "serving-clearing"
  role   = aws_iam_role.serving_clearing.id
  policy = data.aws_iam_policy_document.serving_clearing.json
}
