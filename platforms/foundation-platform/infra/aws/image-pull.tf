# The execution roles that pull the platform's private images with its own narrow policy (infra/aws-base images.tf).
resource "aws_iam_role_policy_attachment" "image_pull" {
  for_each = merge({
    check              = aws_iam_role.check_execution.name
    gongzzang_migrate  = aws_iam_role.gongzzang_migrate_execution.name
    maintenance_spark  = aws_iam_role.maintenance_spark_execution.name
    matching           = aws_iam_role.matching_execution.name
    restore_sign_in    = aws_iam_role.restore_sign_in_execution.name
    restore_validation = aws_iam_role.restore_validation_execution.name
    run                = aws_iam_role.run_execution.name
  }, { for id, role in aws_iam_role.task_lane_execution : "task_lane_${id}" => role.name })
  role       = each.value
  policy_arn = "arn:aws:iam::${local.contract.account.id}:policy/${local.contract.ci.images.pull_policy}"
}
