# The member flow probe on its clock (contract checks.member_flow; the walk is orchestration/load/member-flow.js):
# EventBridge Scheduler starts the load task with the one scenario once a day, and the alarm tells when no walk has passed
# for silent_hours. The walk after a deploy is gongzzang.tf's member_flow_proof, the same task with the same overrides.
locals {
  member_flow = local.contract.checks.member_flow
  # RunTask's overrides, as both callers give them: the scenario and the walk's own size.
  member_flow_overrides = {
    cpu    = tostring(local.member_flow.cpu)
    memory = tostring(local.member_flow.memory)
    containerOverrides = [{
      name    = local.contract.checks.container
      command = [local.contract.checks.load.name, jsonencode({ scenario = local.member_flow.scenario })]
    }]
  }
}

resource "aws_iam_role" "member_flow_schedule" {
  name                 = "${local.project}-member-flow-schedule"
  assume_role_policy   = data.aws_iam_policy_document.scheduler_assume.json
  permissions_boundary = local.workload_boundary
}

data "aws_iam_policy_document" "member_flow_schedule" {
  statement {
    sid       = "RunTheLoadTask"
    actions   = ["ecs:RunTask"]
    resources = ["arn:aws:ecs:${local.contract.region}:${local.contract.account.id}:task-definition/${aws_ecs_task_definition.load.family}:*"]
    condition {
      test     = "ArnEquals"
      variable = "ecs:cluster"
      values   = [aws_ecs_cluster.platform.arn]
    }
  }
  statement {
    sid       = "HandItItsRoles"
    actions   = ["iam:PassRole"]
    resources = [aws_iam_role.load.arn, aws_iam_role.check_execution.arn]
    condition {
      test     = "StringEquals"
      variable = "iam:PassedToService"
      values   = ["ecs-tasks.amazonaws.com"]
    }
  }
}

resource "aws_iam_role_policy" "member_flow_schedule" {
  name   = "run"
  role   = aws_iam_role.member_flow_schedule.id
  policy = data.aws_iam_policy_document.member_flow_schedule.json
}

resource "aws_scheduler_schedule" "member_flow" {
  count                        = length(aws_ecs_service.gongzzang)
  name                         = "${local.project}-member-flow"
  description                  = "The member and listing flow walked once a day."
  schedule_expression          = local.member_flow.schedule
  schedule_expression_timezone = local.member_flow.timezone
  flexible_time_window {
    mode = "OFF"
  }
  target {
    arn      = aws_ecs_cluster.platform.arn
    role_arn = aws_iam_role.member_flow_schedule.arn
    input    = jsonencode(local.member_flow_overrides)
    ecs_parameters {
      task_definition_arn = aws_ecs_task_definition.load.arn
      launch_type         = "FARGATE"
      network_configuration {
        subnets          = local.egress_subnets
        security_groups  = [aws_security_group.load.id]
        assign_public_ip = false
      }
    }
    retry_policy {
      maximum_retry_attempts = 2
    }
  }
  depends_on = [aws_iam_role_policy.member_flow_schedule]
}

# One for each walk that passed: the check prints its verdict only when k6 ended with no step failed.
resource "aws_cloudwatch_log_metric_filter" "member_flow_passed" {
  name           = "${local.project}-member-flow-passed"
  log_group_name = aws_cloudwatch_log_group.check.name
  pattern        = "{ $.scenario = \"${local.member_flow.scenario}\" && $.ended = \"finished\" }"
  metric_transformation {
    name      = local.member_flow.metric
    namespace = local.member_flow.namespace
    value     = "1"
  }
}

resource "aws_cloudwatch_metric_alarm" "member_flow" {
  count               = length(aws_ecs_service.gongzzang)
  alarm_name          = "${local.project}-member-flow-not-passing"
  alarm_description   = "No walk of the member flow (sign in, list, review, report, take down, notifications) has passed for ${local.member_flow.silent_hours} hours: it fails or does not run. Log group ${aws_cloudwatch_log_group.check.name}, the line with \"unfinished\", names the step that failed."
  namespace           = local.member_flow.namespace
  metric_name         = aws_cloudwatch_log_metric_filter.member_flow_passed.metric_transformation[0].name
  statistic           = "Sum"
  period              = 3600
  evaluation_periods  = local.member_flow.silent_hours
  datapoints_to_alarm = local.member_flow.silent_hours
  threshold           = 1
  comparison_operator = "LessThanThreshold"
  treat_missing_data  = "breaching"
  # Its first hour already has the deploy's own walk to count.
  depends_on = [terraform_data.member_flow_proof]
}
