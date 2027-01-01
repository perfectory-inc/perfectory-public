# The images' pusher (contract ci.images): it pushes to the platform's repositories and reads them back, to reuse the
# layers of the image before and to build one image on another. It makes, changes and deletes no repository, and
# deletes no image. The role is the fixed layer's (infra/aws-ci-root roles.tf); this is all it may do.

data "aws_iam_policy_document" "images" {
  # A login is the registry's, not a repository's: the action takes no resource.
  statement {
    sid       = "SignInToTheRegistry"
    actions   = ["ecr:GetAuthorizationToken"]
    resources = ["*"]
  }
  statement {
    sid = "PushAndReadTheReleaseImages"
    actions = [
      "ecr:BatchCheckLayerAvailability",
      "ecr:BatchGetImage",
      "ecr:CompleteLayerUpload",
      "ecr:DescribeImages",
      "ecr:GetDownloadUrlForLayer",
      "ecr:InitiateLayerUpload",
      "ecr:PutImage",
      "ecr:UploadLayerPart",
    ]
    resources = ["arn:aws:ecr:${local.region}:${local.account}:repository/${local.ci.images.repository_prefix}*"]
  }
  # The static files of a release's web, for the windows of older releases (infra/aws-ci-root kept-static.tf): put, never
  # read or deleted. Not a deploy role: the fixed layer lets none of them read an image (reads.tf NoWorkloadData).
  statement {
    sid       = "KeepTheWebsStaticFiles"
    actions   = ["s3:PutObject"]
    resources = [local.kept_static]
  }
}

resource "aws_iam_role_policy" "images" {
  name   = "images"
  role   = local.ci.images.role
  policy = data.aws_iam_policy_document.images.json
}

# The repositories themselves are the base stack's (infra/aws-base images.tf). Their images are never deleted by hand and
# no repository is removed here: ecr:BatchDeleteImage and ecr:DeleteRepository are the SSO profile's.
data "aws_iam_policy_document" "apply_images" {
  statement {
    sid       = "KeepTheImageRepositories"
    actions   = ["ecr:CreateRepository", "ecr:PutImageTagMutability", "ecr:PutLifecyclePolicy", "ecr:TagResource", "ecr:UntagResource"]
    resources = ["arn:aws:ecr:${local.region}:${local.account}:repository/${local.ci.images.repository_prefix}*"]
  }
}
