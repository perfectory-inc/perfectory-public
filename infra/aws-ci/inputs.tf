# The plan role starts the snapshot check before a branch that raises a service to read the catalog may land (contract
# ci.inputs_check, scripts/deploy/aws-stack.py unready_inputs): its launcher alone, which runs that one read-only check
# (infra/aws check.tf inputs_check), and its runs' status. A managed policy of roles.tf's, attached to the plan role.

data "aws_iam_policy_document" "plan_inputs" {
  statement {
    sid       = "StartTheSnapshotCheck"
    actions   = ["states:StartExecution"]
    resources = ["arn:aws:states:${local.region}:${local.account}:stateMachine:${local.ci.inputs_check.launcher}"]
  }
  statement {
    sid       = "ReadItsRuns"
    actions   = ["states:DescribeExecution"]
    resources = ["arn:aws:states:${local.region}:${local.account}:execution:${local.ci.inputs_check.launcher}:*"]
  }
}
