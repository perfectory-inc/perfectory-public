# The masked-lot models' training. The AWS code location's matching assets
# (orchestration/foundation_dagster/matching.py) run only when prod-check launch-training launches them, a 시도 at a time, each
# as a small run of that location with the matching role; the run starts one task of the task definition below through
# Dagster Pipes and waits for it. Two
# containers share the task's own volume: `export` (the code location's image) writes one 시도's scoring pairs with the
# publisher's export-scoring-pairs, as the matching principal (a reader of every declared table, infra/aws-lakekeeper
# identity.tf), whose client the execution role alone injects, or, of tables at AWS Glue, as the task's role, which reads
# as much and nothing else; `train` (the release's matching image, Dockerfile.matching) starts once `export` succeeded,
# reads the export and reports the models through Pipes. No object storage of its own: the export ends with the task.

locals {
  matching      = local.contract.matching
  matching_task = "arn:aws:ecs:${local.contract.region}:${local.contract.account.id}:task-definition/${local.matching.family}"
  matching_logs = "${aws_cloudwatch_log_group.dagster.arn}:log-stream:matching/*"
  # The matching principal's catalog client under the names the publisher reads (lakehouse::catalog CatalogSettings), as
  # data-api.tf's.
  matching_catalog = merge(
    { for field, name in { client_id = "CLIENT_ID", client_secret = "CLIENT_SECRET" } : "FOUNDATION_PLATFORM_LAKEHOUSE_CATALOG_${name}" => "${local.lakekeeper_parameters}/principal/${local.matching.principal}/${field}" },
    { for field, name in { token_uri = "CATALOG_CLIENT_TOKEN_URI", scope = "CATALOG_CLIENT_SCOPE", catalog_uri = "CATALOG_URI", warehouse = "WAREHOUSE" } : "FOUNDATION_PLATFORM_LAKEHOUSE_${name}" => "${local.lakekeeper_parameters}/catalog/${field}" },
  )
  matching_volume = "work"
  matching_log_configuration = {
    logDriver = "awslogs"
    options = {
      awslogs-group         = aws_cloudwatch_log_group.dagster.name
      awslogs-region        = local.contract.region
      awslogs-stream-prefix = "matching"
    }
  }
}

# The task's execution role: write its logs, and read the parameters it injects.
resource "aws_iam_role" "matching_execution" {
  name                 = "${local.project}-${local.contract.matching.execution_role}"
  path                 = local.contract.ecs.run_role_path
  assume_role_policy   = data.aws_iam_policy_document.ecs_tasks_assume.json
  permissions_boundary = local.workload_boundary
}

data "aws_iam_policy_document" "matching_execution" {
  statement {
    sid       = "WriteItsLogs"
    actions   = ["logs:CreateLogStream", "logs:PutLogEvents"]
    resources = [local.matching_logs]
  }
  statement {
    sid       = "InjectTheMatchingClient"
    actions   = ["ssm:GetParameters"]
    resources = values(local.matching_catalog)
  }
  # Its client secret alone, through SSM (the parameters' key hands the run roles' decryption to their IAM).
  statement {
    sid       = "DecryptTheMatchingSecret"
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
      values   = [local.matching_catalog["FOUNDATION_PLATFORM_LAKEHOUSE_CATALOG_CLIENT_SECRET"]]
    }
  }
}

resource "aws_iam_role_policy" "matching_execution" {
  name   = "matching-task"
  role   = aws_iam_role.matching_execution.id
  policy = data.aws_iam_policy_document.matching_execution.json
}

# The task's own role: it reads the tables at AWS Glue (lakehouse-tables.tf read_tables). ECS gives it to both containers.
resource "aws_iam_role" "matching_task" {
  name                 = "${local.project}-${local.contract.matching.task_role}"
  path                 = local.contract.ecs.run_role_path
  assume_role_policy   = data.aws_iam_policy_document.ecs_tasks_assume.json
  permissions_boundary = local.workload_boundary
}

resource "aws_iam_role_policy" "matching_task" {
  name   = "tables"
  role   = aws_iam_role.matching_task.id
  policy = data.aws_iam_policy_document.read_tables.json
}

# Only once the applied release's record names the matching image (a release before it gives null). The parameters are
# the Lakekeeper stack's, applied before this one.
resource "aws_ecs_task_definition" "matching" {
  count                    = var.matching_image == null ? 0 : 1
  family                   = local.matching.family
  requires_compatibilities = ["FARGATE"]
  network_mode             = "awsvpc"
  cpu                      = local.matching.task.cpu
  memory                   = local.matching.task.memory
  execution_role_arn       = aws_iam_role.matching_execution.arn
  task_role_arn            = aws_iam_role.matching_task.arn
  runtime_platform {
    cpu_architecture        = "ARM64"
    operating_system_family = "LINUX"
  }
  ephemeral_storage {
    size_in_gib = local.matching.task.ephemeral_gib
  }
  volume {
    name = local.matching_volume
  }
  container_definitions = jsonencode([
    {
      name      = local.matching.export_container
      image     = var.dagster_image
      essential = false
      # The task's volume belongs to root.
      user    = "0"
      command = ["foundation-outbox-publisher", "export-scoring-pairs"]
      # The 시도 and the deal cap come with the run (matching.py training_task).
      environment = concat(
        [for name, value in local.at_glue ? local.glue_catalog : { FOUNDATION_PLATFORM_LAKEHOUSE_CATALOG_PROVIDER = "iceberg_rest" } : { name = name, value = value }],
        [{ name = "FOUNDATION_PLATFORM_SCORING_PAIRS_OUTPUT", value = "/work/export" }],
      )
      secrets          = [for name, parameter in local.matching_catalog : { name = name, valueFrom = parameter } if !local.at_glue]
      mountPoints      = [{ sourceVolume = local.matching_volume, containerPath = "/work" }]
      logConfiguration = local.matching_log_configuration
    },
    {
      name             = local.matching.train_container
      image            = var.matching_image
      essential        = true
      dependsOn        = [{ containerName = local.matching.export_container, condition = "SUCCESS" }]
      mountPoints      = [{ sourceVolume = local.matching_volume, containerPath = "/work", readOnly = true }]
      logConfiguration = local.matching_log_configuration
    },
  ])
}

# The training runs' role, under the contract's run path, the only path Dagster may pass (dagster.tf): start the task in
# this cluster and watch it, pass it its two roles, read its log (Pipes' messages ride on it), and find its own
# task's network, as maintenance.tf's.
resource "aws_iam_role" "matching" {
  name                 = "${local.project}-${local.contract.matching.role}"
  path                 = local.contract.ecs.run_role_path
  assume_role_policy   = data.aws_iam_policy_document.ecs_tasks_assume.json
  permissions_boundary = local.workload_boundary
}

data "aws_iam_policy_document" "matching" {
  statement {
    sid       = "StartTheMatchingTask"
    actions   = ["ecs:RunTask"]
    resources = ["${local.matching_task}:*"]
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
    resources = [aws_iam_role.matching_execution.arn, aws_iam_role.matching_task.arn]
    condition {
      test     = "StringEquals"
      variable = "iam:PassedToService"
      values   = ["ecs-tasks.amazonaws.com"]
    }
  }
  statement {
    sid       = "ReadTheTasksLog"
    actions   = ["logs:GetLogEvents", "logs:FilterLogEvents"]
    resources = [local.matching_logs]
  }
  statement {
    sid       = "FindItsTasksLog"
    actions   = ["logs:DescribeLogStreams"]
    resources = [aws_cloudwatch_log_group.dagster.arn]
  }
}

resource "aws_iam_role_policy" "matching" {
  name   = "matching"
  role   = aws_iam_role.matching.id
  policy = data.aws_iam_policy_document.matching.json
}
