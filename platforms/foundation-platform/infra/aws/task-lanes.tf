# The ECS tasks a lane has of its own (orchestration/foundation_dagster/task_lane.py): its whole run's (the contract's
# collect.lanes.<id>.task: the map tile bakes, whose GDAL and tippecanoe only the tiles image holds, and the document readers),
# whose keys are vended in the task and never pass through RunTask's overrides; or its files' (collect.lanes.<id>.files.task), which
# only brings files to the work store: the V-World sweep's RAON archives, on X86_64 because the vendor's RAON K agent is amd64
# only. The contract names that exception with its reason, and orchestration/tests/test_task_lane.py allows no other
# architecture but ARM64 in these stacks. The lane's run (its role, collect.tf) starts the task through Dagster Pipes and waits
# for it. A task definition only once the apply names the task's image.

variable "raon_image" {
  description = "The release's RAON archives task image (services/foundation-provider-acquisition-worker/Dockerfile, linux/amd64: the vendor's agent, the browser and the program that brings the files); null: nothing runs it, and there is no task definition yet."
  type        = string
  default     = null
  validation {
    condition     = var.raon_image == null || can(regex("^${local.image_registry}raon:[0-9a-f]{20}$", var.raon_image))
    error_message = "The image is this account's private registry's own, by the tag that hashes what it is made of (scripts/deploy/images.py)."
  }
}

variable "tiles_image" {
  description = "The release's tiles task image (orchestration/deploy/Dockerfile.aws-tiles, linux/arm64: GDAL, tippecanoe and the lane runner's packages); null: nothing runs it, and there is no task definition yet."
  type        = string
  default     = null
  validation {
    condition     = var.tiles_image == null || can(regex("^${local.image_registry}tiles:[0-9a-f]{20}$", var.tiles_image))
    error_message = "The image is this account's private registry's own, by the tag that hashes what it is made of (scripts/deploy/images.py)."
  }
}

variable "documents_image" {
  description = "The release's documents task image (orchestration/deploy/Dockerfile.aws-documents, linux/arm64: what the notices' reader opens papers with, and the lane runner's packages); null: nothing runs it, and there is no task definition yet."
  type        = string
  default     = null
  validation {
    condition     = var.documents_image == null || can(regex("^${local.image_registry}documents:[0-9a-f]{20}$", var.documents_image))
    error_message = "The image is this account's private registry's own, by the tag that hashes what it is made of (scripts/deploy/images.py)."
  }
}

locals {
  # Each lane with a task of its own (its whole run's, `task`, or its files', `files.task`), to that task in one shape:
  # the lane's role, and its agent and its disk beyond Fargate's default, or null.
  task_lane_declared = { for id, lane in local.collect.lanes : id => merge(try(lane.task, lane.files.task), { role = lane.role }) if try(lane.task, lane.files.task, null) != null }
  task_lanes = { for id, task in local.task_lane_declared : id => {
    family                = task.family
    container             = task.container
    image                 = task.image
    cpu                   = task.cpu
    memory                = task.memory
    cpu_architecture      = task.cpu_architecture
    role                  = task.role
    ephemeral_storage_gib = try(task.ephemeral_storage_gib, null)
    agent                 = try(task.agent, null)
    whole_run             = can(local.collect.lanes[id].task)
  } }
  # Each task's image, by the name the contract gives it.
  task_lane_images = { raon = var.raon_image, tiles = var.tiles_image, documents = var.documents_image }
  # A whole run's task holds tools alone: our programs come from the code location's image (the contract's collect.task_code).
  task_code = local.collect.task_code
  # Each task's containers log to the platform's group, under the lane's prefix (the execution role's one grant).
  task_lane_logs = { for id, task in local.task_lanes : id => {
    logDriver = "awslogs"
    options = {
      awslogs-group         = aws_cloudwatch_log_group.dagster.name
      awslogs-region        = local.contract.region
      awslogs-stream-prefix = "task-${id}"
    }
  } }
}

# The task's execution role: write its log, and pull its image (image-pull.tf).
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
  for_each                 = { for id, task in local.task_lanes : id => task if local.task_lane_images[task.image] != null }
  family                   = each.value.family
  requires_compatibilities = ["FARGATE"]
  network_mode             = "awsvpc"
  cpu                      = each.value.cpu
  memory                   = each.value.memory
  execution_role_arn       = aws_iam_role.task_lane_execution[each.key].arn
  task_role_arn            = aws_iam_role.task_lane[each.key].arn
  runtime_platform {
    # The contract's, the one exception it names with its reason (files.task.architecture_reason).
    cpu_architecture        = each.value.cpu_architecture
    operating_system_family = "LINUX"
  }
  # The task's disk past Fargate's default 20 GiB (the contract's task.ephemeral_storage_gib, W135: a tile bake holds its
  # handoff, the GDAL sequence, tippecanoe's spill and the archive).
  dynamic "ephemeral_storage" {
    for_each = each.value.ephemeral_storage_gib == null ? [] : [each.value.ephemeral_storage_gib]
    content {
      size_in_gib = ephemeral_storage.value
    }
  }
  # The task's agent (the contract's files.task.agent, W123o): a container of its own beside the task's, with its own
  # user and Fargate's default private PID and mount namespaces; the one directory they share is ready_file's.
  dynamic "volume" {
    for_each = each.value.agent == null ? [] : [each.value.agent.container]
    content {
      name = volume.value
    }
  }
  dynamic "volume" {
    for_each = each.value.whole_run ? [local.task_code.container] : []
    content {
      name = volume.value
    }
  }
  container_definitions = jsonencode(concat([merge({
    name                   = each.value.container
    image                  = local.task_lane_images[each.value.image]
    essential              = true
    readonlyRootFilesystem = false
    linuxParameters        = { initProcessEnabled = true }
    logConfiguration       = local.task_lane_logs[each.key]
    }, concat([for agent in [each.value.agent] : {
      dependsOn   = [{ containerName = agent.container, condition = "START" }]
      mountPoints = [{ sourceVolume = agent.container, containerPath = dirname(agent.ready_file), readOnly = true }]
      } if agent != null], [for code in [local.task_code] : {
      dependsOn   = [{ containerName = code.container, condition = "SUCCESS" }]
      mountPoints = [{ sourceVolume = code.container, containerPath = code.directory, readOnly = true }]
    } if each.value.whole_run])...)], [for code in [local.task_code] : {
    name                   = code.container
    image                  = var.dagster_image
    essential              = false
    user                   = "0"
    command                = code.command
    readonlyRootFilesystem = true
    mountPoints            = [{ sourceVolume = code.container, containerPath = code.handed, readOnly = false }]
    logConfiguration       = local.task_lane_logs[each.key]
    } if each.value.whole_run], [for agent in [each.value.agent] : {
    # No environment of its own and no health check: ECS gives every container the task role's credential URI, so the
    # agent starts under env -i (entry_point) and nothing ECS runs with that environment stays beside it. Not essential:
    # the task ends with the task's container, and the agent ends with status 0 on the stop signal.
    name                   = agent.container
    image                  = local.task_lane_images[each.value.image]
    essential              = false
    user                   = agent.user
    entryPoint             = agent.entry_point
    readonlyRootFilesystem = false
    mountPoints            = [{ sourceVolume = agent.container, containerPath = dirname(agent.ready_file), readOnly = false }]
    logConfiguration       = local.task_lane_logs[each.key]
  } if agent != null]))
}

# The task's own role: what the task's command asks AWS, and nothing more. It reads the lane's source keys and reaches the
# lane's places in the work store (collect.tf lane_work); one that holds the lane's whole run also asks the lane's vend alias
# for the lane's R2 keys (the vendor scopes them to the lane's write_prefixes), renews them through it, and reads the database
# role's secret (collect_lane.collect). The source slots' own policies admit it beside the lane's role (collect.tf). Its log is
# the execution role's; it starts, tags, watches and passes nothing (orchestration/tests/test_task_lane.py refuses ecs: and
# iam: here).
resource "aws_iam_role" "task_lane" {
  for_each             = local.task_lanes
  name                 = "${local.project}-${each.value.role}-task"
  path                 = local.contract.ecs.run_role_path
  assume_role_policy   = data.aws_iam_policy_document.ecs_tasks_assume.json
  permissions_boundary = local.workload_boundary
}

data "aws_iam_policy_document" "task_lane" {
  for_each = local.task_lanes
  source_policy_documents = concat([data.aws_iam_policy_document.lane_work[each.key].json],
  [for id, files in data.aws_iam_policy_document.lane_files : files.json if id == each.key])
  dynamic "statement" {
    for_each = each.value.whole_run ? [each.key] : []
    content {
      sid       = "AskTheVendorForThisLane"
      actions   = ["lambda:InvokeFunction"]
      resources = [aws_lambda_alias.lane[each.key].arn]
    }
  }
  # The lane's database role (collect.tf), which its command connects as in the task.
  dynamic "statement" {
    for_each = each.value.whole_run ? [each.key] : []
    content {
      sid       = "ReadTheDatabaseRole"
      actions   = ["secretsmanager:GetSecretValue"]
      resources = [local.lane_database_secret[each.key]]
    }
  }
  dynamic "statement" {
    for_each = length(local.collect.lanes[each.key].secrets) > 0 ? [local.collect.lanes[each.key].secrets] : []
    content {
      sid       = "ReadItsSourceKeys"
      actions   = ["secretsmanager:GetSecretValue"]
      resources = [for name in statement.value : aws_secretsmanager_secret.source[name].arn]
    }
  }
  # The lane's catalog client, as its run role reads it (collect.tf): the task's command reads the catalog (the tile steps
  # read the served table through it).
  dynamic "statement" {
    for_each = contains(keys(local.lakekeeper_lanes), each.key) ? [each.key] : []
    content {
      sid       = "ReadItsCatalogClient"
      actions   = ["ssm:GetParameters"]
      resources = concat([for field in ["client_id", "client_secret"] : "${local.lakekeeper_parameters}/principal/${statement.value}/${field}"], local.lakekeeper_catalog)
    }
  }
  dynamic "statement" {
    for_each = contains(keys(local.lakekeeper_lanes), each.key) ? [each.key] : []
    content {
      sid       = "DecryptItsClientSecret"
      actions   = ["kms:Decrypt"]
      resources = ["arn:aws:kms:${local.contract.region}:${local.contract.account.id}:key/*"]
      condition {
        test     = "StringEquals"
        variable = "kms:ViaService"
        values   = ["ssm.${local.contract.region}.amazonaws.com"]
      }
      condition {
        test     = "StringEquals"
        variable = "kms:EncryptionContext:PARAMETER_ARN"
        values   = ["${local.lakekeeper_parameters}/principal/${statement.value}/client_secret"]
      }
    }
  }
}

resource "aws_iam_role_policy" "task_lane" {
  for_each = local.task_lanes
  name     = "task-lane"
  role     = aws_iam_role.task_lane[each.key].id
  policy   = data.aws_iam_policy_document.task_lane[each.key].json
}

# What a task lane's run adds to its role (collect.tf's lane policy): start its task in this cluster and watch it,
# pass the task its execution role and its own role (never the lane's), read the task's log (Pipes' messages ride on it), and find
# its own task's network (dagster-aws's get_task_kwargs_from_current_task), as the maintenance runs do (maintenance.tf).
data "aws_iam_policy_document" "task_lane_run" {
  for_each = local.task_lanes
  statement {
    sid       = "StartItsTask"
    actions   = ["ecs:RunTask"]
    resources = ["arn:aws:ecs:${local.contract.region}:${local.contract.account.id}:task-definition/${each.value.family}:*"]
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
    resources = [aws_iam_role.task_lane_execution[each.key].arn, aws_iam_role.task_lane[each.key].arn]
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
  # Pipes' CloudWatch reader first asks whether its task's stream exists (dagster-aws 0.29.27
  # pipes/message_readers.py PipesCloudWatchLogReader.target_is_readable: DescribeLogStreams with the stream as
  # prefix), an action on the log group, which names streams and reads none (W123m: without it the RAON files run
  # 2026-12-03 e4063e28 lost its task's messages, AccessDeniedException).
  statement {
    sid       = "FindItsTasksLog"
    actions   = ["logs:DescribeLogStreams"]
    resources = [aws_cloudwatch_log_group.dagster.arn]
  }
}

resource "aws_iam_role_policy" "task_lane_run" {
  for_each = local.task_lanes
  name     = "task-lane-run"
  role     = aws_iam_role.lane[each.key].id
  policy   = data.aws_iam_policy_document.task_lane_run[each.key].json
}
