# The daily standing run (EGM review item 5; contract member_api.standing): its run role, under the run path Dagster may
# pass. The run (orchestration/foundation_dagster/member_standing.py) runs the member API's `check-standing` as the
# member service's role and asks the tax office with the data.go.kr key, whose slot lets this role read it (collect.tf),
# then ends the listings of the ones closed for good or left empty as the listing hold role (the listing API's wind-up).

resource "aws_iam_role" "member_standing" {
  name                 = "${local.project}-${local.contract.member_api.standing.role}"
  path                 = local.contract.ecs.run_role_path
  assume_role_policy   = data.aws_iam_policy_document.ecs_tasks_assume.json
  permissions_boundary = local.workload_boundary
}

data "aws_iam_policy_document" "member_standing" {
  statement {
    sid       = "ReadTheMemberAndListingHoldRolesAndTheTaxOfficeKey"
    actions   = ["secretsmanager:GetSecretValue"]
    resources = [data.aws_secretsmanager_secret.foundation_member.arn, data.aws_secretsmanager_secret.foundation_listing_holder.arn, aws_secretsmanager_secret.source[local.contract.member_api.business_registry_key].arn]
  }
}

resource "aws_iam_role_policy" "member_standing" {
  name   = "member-standing"
  role   = aws_iam_role.member_standing.id
  policy = data.aws_iam_policy_document.member_standing.json
}
