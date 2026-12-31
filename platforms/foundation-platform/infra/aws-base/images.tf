# The platform's private image repositories (contract ci.images), one for each image an apply runs and one for the images
# we do not build. Only the release's role pushes to them (infra/aws-ci images.tf); a task pulls with its execution role.

resource "aws_ecr_repository" "image" {
  for_each             = toset(concat(local.image_repositories, [local.contract.ci.images.mirrors_repository]))
  name                 = "${local.contract.ci.images.repository_prefix}${each.key}"
  image_tag_mutability = "IMMUTABLE"
}

resource "aws_ecr_lifecycle_policy" "image" {
  for_each   = toset(local.image_repositories)
  repository = aws_ecr_repository.image[each.key].name
  policy = jsonencode({ rules = [{
    rulePriority = 1
    description  = "The newest ${local.contract.ci.images.keep} images"
    selection    = { tagStatus = "any", countType = "imageCountMoreThan", countNumber = local.contract.ci.images.keep }
    action       = { type = "expire" }
  }] })
}

# What an execution role needs to start a task from one of them. Every execution role without AWS's own
# AmazonECSTaskExecutionRolePolicy, which also writes any log, takes this one.
data "aws_iam_policy_document" "image_pull" {
  statement {
    sid       = "SignInToTheRegistry"
    actions   = ["ecr:GetAuthorizationToken"]
    resources = ["*"]
  }
  statement {
    sid       = "PullThePlatformsImages"
    actions   = ["ecr:BatchCheckLayerAvailability", "ecr:BatchGetImage", "ecr:GetDownloadUrlForLayer"]
    resources = [for repository in aws_ecr_repository.image : repository.arn]
  }
}

resource "aws_iam_policy" "image_pull" {
  name   = local.contract.ci.images.pull_policy
  policy = data.aws_iam_policy_document.image_pull.json
}

resource "aws_iam_role_policy_attachment" "image_pull" {
  for_each   = aws_iam_role.one_off_execution
  role       = each.value.name
  policy_arn = aws_iam_policy.image_pull.arn
}

locals {
  image_repositories = concat(local.contract.ci.images.repositories, local.contract.ci.images.retired_repositories)

  # Every image the platform runs is here: its own by the tag the release gave it (scripts/deploy/images.py), the ones it
  # does not build by the digest the version contract pins.
  image_registry = "${local.contract.account.id}.dkr-ecr.${local.contract.region}.on.aws/${local.contract.ci.images.repository_prefix}"
  image_mirrors  = "${local.image_registry}${local.contract.ci.images.mirrors_repository}"
}
