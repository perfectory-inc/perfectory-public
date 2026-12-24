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
