# The lanes whose command runs in an ECS task of its own (orchestration/dagster/aws/task_lane.py; root ADR-0170,
# 2026-12-03 W123h note): the contract's collect.lanes.<id>.task. The one there is the RAON archives' lane, on X86_64
# because the vendor's RAON K agent is amd64 only; the contract names that exception with its reason, and
# orchestration/tests/test_task_lane.py allows no other architecture but ARM64 in these stacks. The lane's run (its
# role, collect.tf) starts the task through Dagster Pipes and waits for it. The task carries the lane's role too, so
# the lane's keys are vended in the task and never pass through RunTask's overrides. A task definition only once the
# applied release's record names the lane's image (a release before it gives null).

variable "raon_image" {
  description = "The release's RAON archives task image by digest (orchestration/dagster/Dockerfile.aws-raon, linux/amd64: the vendor's agent, the browser, the worker and the release's amd64 publisher), from the commit's verified record (scripts/deploy/aws-release-images.py writes it); null: the record is of a release before that image, and there is no task definition yet."
  type        = string
  default     = null
  validation {
    condition     = var.raon_image == null || (startswith(coalesce(var.raon_image, "-"), "${local.contract.images.repository}@") && can(regex("^sha256:[0-9a-f]{64}$", trimprefix(coalesce(var.raon_image, "-"), "${local.contract.images.repository}@"))))
    error_message = "The image is the contract's release repository (images.repository) by digest: never a tag, never another repository."
  }
}

locals {
  task_lanes = { for id, lane in local.collect.lanes : id => lane if try(lane.task, null) != null }
  # Each task lane's image, by the name the release's record gives it (the lane's task.image).
  task_lane_images = { raon = var.raon_image }
}

# The task's execution role: write its log, nothing else (its image is public in GHCR, pulled anonymously).
resource "aws_iam_role" "task_lane_execution" {
  for_each             = local.task_lanes
  name                 = "${local.project}-${each.value.role}-execution"
  path                 = local.contract.ecs.run_role_path
  assume_role_policy   = data.aws_iam_policy_document.ecs_tasks_assume.json
  permissions_boundary = local.workload_boundary
}

data "aws_iam_policy_document" "task_lane_execution" {
  for_each = local.task_lanes
  statement {
    sid       = "WriteItsLog"
    actions   = ["logs:CreateLogStream", "logs:PutLogEvents"]
    resources = ["${aws_cloudwatch_log_group.dagster.arn}:log-stream:task-${each.key}/*"]
  }
}

resource "aws_iam_role_policy" "task_lane_execution" {
  for_each = local.task_lanes
  name     = "task-lane-execution"
  role     = aws_iam_role.task_lane_execution[each.key].id
  policy   = data.aws_iam_policy_document.task_lane_execution[each.key].json
}

resource "aws_ecs_task_definition" "task_lane" {
  for_each                 = { for id, lane in local.task_lanes : id => lane if local.task_lane_images[lane.task.image] != null }
  family                   = each.value.task.family
  requires_compatibilities = ["FARGATE"]
  network_mode             = "awsvpc"
  cpu                      = each.value.task.cpu
  memory                   = each.value.task.memory
  execution_role_arn       = aws_iam_role.task_lane_execution[each.key].arn
  task_role_arn            = aws_iam_role.lane[each.key].arn
  runtime_platform {
    # The contract's, the one exception it names with its reason (task.architecture_reason).
    cpu_architecture        = each.value.task.cpu_architecture
    operating_system_family = "LINUX"
  }
  container_definitions = jsonencode([{
    name                   = each.value.task.container
    image                  = local.task_lane_images[each.value.task.image]
    essential              = true
    readonlyRootFilesystem = false
    linuxParameters        = { initProcessEnabled = true }
    logConfiguration = {
      logDriver = "awslogs"
      options = {
        awslogs-group         = aws_cloudwatch_log_group.dagster.name
        awslogs-region        = local.contract.region
        awslogs-stream-prefix = "task-${each.key}"
      }
    }
  }])
}

# What a task lane's run adds to its role (collect.tf's lane policy): start its task in this cluster and watch it,
# pass the task its execution role and the lane's own role, read the task's log (Pipes' messages ride on it), and find
# its own task's network (dagster-aws's get_task_kwargs_from_current_task), as the maintenance runs do (maintenance.tf).
data "aws_iam_policy_document" "task_lane_run" {
  for_each = local.task_lanes
  statement {
    sid       = "StartItsTask"
    actions   = ["ecs:RunTask"]
    resources = ["arn:aws:ecs:${local.contract.region}:${local.contract.account.id}:task-definition/${each.value.task.family}:*"]
    condition {
      test     = "ArnEquals"
      variable = "ecs:cluster"
      values   = [aws_ecs_cluster.platform.arn]
    }
  }
  statement {
    sid       = "WatchTasksInThisCluster"
    actions   = ["ecs:DescribeTasks", "ecs:StopTask"]
    resources = ["arn:aws:ecs:${local.contract.region}:${local.contract.account.id}:task/${aws_ecs_cluster.platform.name}/*"]
  }
  # DescribeTaskDefinition and DescribeNetworkInterfaces take no narrower resource.
  statement {
    sid       = "ReadTheTaskDefinitionFindTheNetwork"
    actions   = ["ecs:DescribeTaskDefinition", "ec2:DescribeNetworkInterfaces"]
    resources = ["*"]
  }
  statement {
    sid       = "TagTheTaskItStarts"
    actions   = ["ecs:TagResource"]
    resources = ["arn:aws:ecs:${local.contract.region}:${local.contract.account.id}:task/${aws_ecs_cluster.platform.name}/*"]
    condition {
      test     = "StringEquals"
      variable = "ecs:CreateAction"
      values   = ["RunTask"]
    }
  }
  statement {
    sid       = "PassTheTaskItsRoles"
    actions   = ["iam:PassRole"]
    resources = [aws_iam_role.task_lane_execution[each.key].arn, aws_iam_role.lane[each.key].arn]
    condition {
      test     = "StringEquals"
      variable = "iam:PassedToService"
      values   = ["ecs-tasks.amazonaws.com"]
    }
  }
  statement {
    sid       = "ReadItsTasksLog"
    actions   = ["logs:GetLogEvents", "logs:FilterLogEvents"]
    resources = ["${aws_cloudwatch_log_group.dagster.arn}:log-stream:task-${each.key}/*"]
  }
}

resource "aws_iam_role_policy" "task_lane_run" {
  for_each = local.task_lanes
  name     = "task-lane-run"
  role     = aws_iam_role.lane[each.key].id
  policy   = data.aws_iam_policy_document.task_lane_run[each.key].json
}
