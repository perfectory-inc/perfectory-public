# The execution roles that pull the platform's private images with its own narrow policy (infra/aws-base images.tf).
resource "aws_iam_role_policy_attachment" "image_pull" {
  for_each = {
    authz              = aws_iam_role.authz_execution.name
    catalog            = aws_iam_role.catalog_execution.name
    database_bootstrap = aws_iam_role.database_bootstrap_execution.name
    reconciler         = aws_iam_role.reconciler_execution.name
  }
  role       = each.value
  policy_arn = "arn:aws:iam::${local.account}:policy/${local.platform.ci.images.pull_policy}"
}

locals {
  # Every image the platform runs is here: its own by the tag the release gave it (scripts/deploy/images.py), the ones it
  # does not build by the digest the version contract pins.
  image_registry = "${local.account}.dkr-ecr.${local.platform.region}.on.aws/${local.platform.ci.images.repository_prefix}"
  image_mirrors  = "${local.image_registry}${local.platform.ci.images.mirrors_repository}"
}
