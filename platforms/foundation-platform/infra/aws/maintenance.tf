# Iceberg's own maintenance of the Lakekeeper catalog's tables. The AWS code location's maintenance assets
# (orchestration/foundation_dagster/maintenance.py) run as small runs of that location, with the maintenance role; each run
# starts one task of the Spark task definition below through Dagster Pipes (dagster_aws.pipes.PipesECSClient) and waits
# for it. The task is Spark with Iceberg's runtime (the release's maintenance image, Dockerfile.maintenance);
# its execution role injects the maintenance principal's catalog client from that principal's parameters, whose key lets
# no other role decrypt its secret (infra/aws-lakekeeper parameters.tf); storage is reached with the credentials the catalog vends per table,
# never a key of its own. No code server of its own (owner, 2026-12-02).

locals {
  maintenance       = local.contract.maintenance
  maintenance_aws   = jsondecode(file("${path.module}/../../contracts/lakehouse/lakehouse-maintenance.contract.json")).aws
  maintenance_spark = "arn:aws:ecs:${local.contract.region}:${local.contract.account.id}:task-definition/${local.maintenance.spark_family}"
  # The catalog client it injects: the maintenance principal's parameters and the catalog's address (by full ARN, as ECS
  # takes a parameter of the same Region by name or ARN).
  maintenance_client = merge(
    { for field in ["client_id", "client_secret"] : field => "${local.lakekeeper_parameters}/principal/${local.maintenance.principal}/${field}" },
    { for field in ["token_uri", "scope", "catalog_uri", "warehouse"] : field => "${local.lakekeeper_parameters}/catalog/${field}" },
  )
}

# The Spark task's execution role: write its logs, and read the parameters it injects.
resource "aws_iam_role" "maintenance_spark_execution" {
  name                 = "${local.project}-${local.contract.maintenance.spark_execution_role}"
  path                 = local.contract.ecs.run_role_path
  assume_role_policy   = data.aws_iam_policy_document.ecs_tasks_assume.json
  permissions_boundary = local.workload_boundary
}

data "aws_iam_policy_document" "maintenance_spark_execution" {
  statement {
    sid       = "WriteItsLogs"
    actions   = ["logs:CreateLogStream", "logs:PutLogEvents"]
    resources = ["${aws_cloudwatch_log_group.dagster.arn}:log-stream:maintenance-spark/*"]
  }
  statement {
    sid       = "InjectTheMaintenanceClient"
    actions   = ["ssm:GetParameters"]
    resources = values(local.maintenance_client)
  }
  # Its client secret alone, through SSM (the parameters' key hands the run roles' decryption to their IAM).
  statement {
    sid       = "DecryptTheMaintenanceSecret"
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
      values   = [local.maintenance_client["client_secret"]]
    }
  }
}

resource "aws_iam_role_policy" "maintenance_spark_execution" {
  name   = "maintenance-spark"
  role   = aws_iam_role.maintenance_spark_execution.id
  policy = data.aws_iam_policy_document.maintenance_spark_execution.json
}

# The Spark task's own role, which is all it has at AWS Glue's catalog (lakehouse-tables.tf); at the Lakekeeper catalog
# it writes with the client its execution role injects.
resource "aws_iam_role" "maintenance_spark" {
  name                 = "${local.project}-${local.contract.maintenance.spark_role}"
  path                 = local.contract.ecs.run_role_path
  assume_role_policy   = data.aws_iam_policy_document.ecs_tasks_assume.json
  permissions_boundary = local.workload_boundary
}

data "aws_iam_policy_document" "maintenance_spark" {
  statement {
    sid       = "MoveTheTables"
    actions   = ["glue:GetCatalog", "glue:GetDatabase", "glue:GetTable", "glue:UpdateTable"]
    resources = concat(local.glue_over_tables, local.glue_tables)
  }
  statement {
    sid       = "ListTheTablesFiles"
    actions   = ["s3:ListBucket"]
    resources = [local.tables_home]
  }
  # What no snapshot names any more is deleted here alone.
  statement {
    sid       = "WriteAndDeleteTheTablesFiles"
    actions   = ["s3:AbortMultipartUpload", "s3:DeleteObject", "s3:GetObject", "s3:PutObject"]
    resources = ["${local.tables_files}/*"]
  }
}

resource "aws_iam_role_policy" "maintenance_spark" {
  name   = "tables"
  role   = aws_iam_role.maintenance_spark.id
  policy = data.aws_iam_policy_document.maintenance_spark.json
}

# Only once the applied release's record names the maintenance image (a release before it gives null). The parameters
# are the Lakekeeper stack's, applied before this one.
resource "aws_ecs_task_definition" "maintenance_spark" {
  count                    = var.maintenance_image == null ? 0 : 1
  family                   = local.maintenance.spark_family
  requires_compatibilities = ["FARGATE"]
  network_mode             = "awsvpc"
  cpu                      = local.maintenance_aws.run.cpu
  memory                   = local.maintenance_aws.run.memory
  execution_role_arn       = aws_iam_role.maintenance_spark_execution.arn
  task_role_arn            = aws_iam_role.maintenance_spark.arn
  runtime_platform {
    cpu_architecture        = "ARM64"
    operating_system_family = "LINUX"
  }
  container_definitions = jsonencode([{
    name      = local.maintenance.spark_container
    image     = var.maintenance_image
    essential = true
    secrets = [for field in ["client_id", "client_secret", "token_uri", "scope", "catalog_uri", "warehouse"] : {
      name      = upper(field)
      valueFrom = local.maintenance_client[field]
    }]
    # Spark in local mode names its driver by the host's name, which a task's container need not resolve (the release
    # build's network-less check failed on it, 2026-12-02): the driver is this container, so it is localhost.
    environment            = [{ name = "SPARK_LOCAL_HOSTNAME", value = "localhost" }]
    readonlyRootFilesystem = false
    linuxParameters        = { initProcessEnabled = true }
    logConfiguration = {
      logDriver = "awslogs"
      options = {
        awslogs-group         = aws_cloudwatch_log_group.dagster.name
        awslogs-region        = local.contract.region
        awslogs-stream-prefix = "maintenance-spark"
      }
    }
  }])
}

# The maintenance runs' role, under the contract's run path, the only path Dagster may pass (dagster.tf): start the
# Spark task in this cluster and watch it, pass it its two roles, read its log (Pipes' messages ride on it), and
# find its own task's network (dagster-aws's get_task_kwargs_from_current_task), as the run launcher does.
resource "aws_iam_role" "maintenance" {
  name                 = "${local.project}-${local.contract.maintenance.role}"
  path                 = local.contract.ecs.run_role_path
  assume_role_policy   = data.aws_iam_policy_document.ecs_tasks_assume.json
  permissions_boundary = local.workload_boundary
}

data "aws_iam_policy_document" "maintenance" {
  statement {
    sid       = "StartTheSparkTask"
    actions   = ["ecs:RunTask"]
    resources = ["${local.maintenance_spark}:*"]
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
  # Pipes tags the task it starts with the run's identity; tagging is allowed at that launch only.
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
    sid       = "PassTheSparkTaskItsRoles"
    actions   = ["iam:PassRole"]
    resources = [aws_iam_role.maintenance_spark_execution.arn, aws_iam_role.maintenance_spark.arn]
    condition {
      test     = "StringEquals"
      variable = "iam:PassedToService"
      values   = ["ecs-tasks.amazonaws.com"]
    }
  }
  statement {
    sid       = "ReadTheSparkTasksLog"
    actions   = ["logs:GetLogEvents", "logs:FilterLogEvents"]
    resources = ["${aws_cloudwatch_log_group.dagster.arn}:log-stream:maintenance-spark/*"]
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

resource "aws_iam_role_policy" "maintenance" {
  name   = "maintenance"
  role   = aws_iam_role.maintenance.id
  policy = data.aws_iam_policy_document.maintenance.json
}

output "maintenance_role" {
  value = aws_iam_role.maintenance.arn
}
