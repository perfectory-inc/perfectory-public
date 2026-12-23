# Dagster on AWS: its cluster, its database and the role it connects as, its always-on
# services (the webserver and the daemon, each its own), the roles its run tasks may carry, and the alarms
# that say one is not running or the disk is filling. Names and sizes are the contract's
# (config/aws-platform.contract.json: ecs, dagster, database, alarms); the image is the release's Dagster
# image by digest, given at apply time. Collectors move in from A2, one at a time.

variable "dagster_image" {
  description = "The release's AWS code-location image by digest, from the commit's verified record (scripts/deploy/aws-release-images.py writes it). The service runs it, and every run task Dagster launches runs it too."
  type        = string
  validation {
    condition     = startswith(var.dagster_image, "${local.contract.images.repository}@") && can(regex("^sha256:[0-9a-f]{64}$", trimprefix(var.dagster_image, "${local.contract.images.repository}@")))
    error_message = "The image is the contract's release repository (images.repository) by digest: never a tag, never another repository."
  }
}

variable "maintenance_image" {
  description = "The release's maintenance Spark image by digest (the stock Spark image with Iceberg's runtime, Dagster Pipes and the procedure program), from the commit's verified record (scripts/deploy/aws-release-images.py writes it); null: the record is of a release before that image, and there is no Spark task definition yet."
  type        = string
  default     = null
  validation {
    condition     = var.maintenance_image == null || (startswith(coalesce(var.maintenance_image, "-"), "${local.contract.images.repository}@") && can(regex("^sha256:[0-9a-f]{64}$", trimprefix(coalesce(var.maintenance_image, "-"), "${local.contract.images.repository}@"))))
    error_message = "The image is the contract's release repository (images.repository) by digest: never a tag, never another repository."
  }
}

variable "matching_image" {
  description = "The release's masked-lot training image by digest (Splink on DuckDB, Dagster Pipes and the training program), from the commit's verified record (scripts/deploy/aws-release-images.py writes it); null: the record is of a release before that image, and there is no matching task definition yet."
  type        = string
  default     = null
  validation {
    condition     = var.matching_image == null || (startswith(coalesce(var.matching_image, "-"), "${local.contract.images.repository}@") && can(regex("^sha256:[0-9a-f]{64}$", trimprefix(coalesce(var.matching_image, "-"), "${local.contract.images.repository}@"))))
    error_message = "The image is the contract's release repository (images.repository) by digest: never a tag, never another repository."
  }
}

variable "dagster_service_image" {
  description = "The release's AWS Dagster image by digest (the webserver and the daemon: Dagster, its instance and workspace files, no location's code), from the commit's verified record (scripts/deploy/aws-release-images.py writes it). It changes only when its inputs do, so a code release leaves the service running."
  type        = string
  validation {
    condition     = startswith(var.dagster_service_image, "${local.contract.images.repository}@") && can(regex("^sha256:[0-9a-f]{64}$", trimprefix(var.dagster_service_image, "${local.contract.images.repository}@")))
    error_message = "The image is the contract's release repository (images.repository) by digest: never a tag, never another repository."
  }
}

locals {
  dagster  = local.contract.dagster
  database = local.contract.database
  # Image pins are the repository's one contract (the bootstrap's postgres client comes from there).
  versions = jsondecode(file("${path.module}/../../../../tools/technology-versions.contract.json"))
}

resource "aws_ecs_cluster" "platform" {
  name = local.contract.ecs.cluster
  setting {
    name  = "containerInsights"
    value = "disabled"
  }
}

# The capacity a run task may ask for (contract ecs.run_capacity_provider_strategy, W128): FARGATE for the services,
# which name their launch_type, and every provider the runs' strategy names. No default strategy: every caller names
# its launch type or its strategy.
locals {
  # The providers the always-on services name (contract ecs.service_capacity_reason), offered by the cluster too.
  service_capacity_providers = distinct(concat(
    [for process in local.dagster.services : process.capacity_provider],
    [for location in local.code_locations : location.capacity_provider],
    [local.identity_service.capacity_provider],
  ))
}

resource "aws_ecs_cluster_capacity_providers" "platform" {
  cluster_name       = aws_ecs_cluster.platform.name
  capacity_providers = distinct(concat(["FARGATE"], [for each in local.contract.ecs.run_capacity_provider_strategy : each.capacityProvider], local.service_capacity_providers))
}

resource "aws_cloudwatch_log_group" "dagster" {
  name              = local.dagster.log_group
  retention_in_days = local.contract.logs.retention_days
}

# The service and its run tasks: nothing comes in; out to the internet over TLS and to the database.
resource "aws_security_group" "tasks" {
  name        = "${local.project}-tasks"
  description = "Dagster service and run tasks: no inbound"
  vpc_id      = aws_vpc.platform.id
}

resource "aws_vpc_security_group_egress_rule" "tasks_https" {
  security_group_id = aws_security_group.tasks.id
  ip_protocol       = "tcp"
  from_port         = 443
  to_port           = 443
  cidr_ipv4         = "0.0.0.0/0"
}

resource "aws_vpc_security_group_egress_rule" "tasks_database" {
  security_group_id            = aws_security_group.tasks.id
  ip_protocol                  = "tcp"
  from_port                    = 5432
  to_port                      = 5432
  referenced_security_group_id = aws_security_group.database.id
}

resource "aws_security_group" "database" {
  name        = "${local.project}-database"
  description = "Postgres: from the tasks only"
  vpc_id      = aws_vpc.platform.id
}

resource "aws_vpc_security_group_ingress_rule" "database_from_tasks" {
  security_group_id            = aws_security_group.database.id
  ip_protocol                  = "tcp"
  from_port                    = 5432
  to_port                      = 5432
  referenced_security_group_id = aws_security_group.tasks.id
}

resource "aws_db_subnet_group" "platform" {
  name       = local.database.identifier
  subnet_ids = [for subnet in aws_subnet.private : subnet.id]
}

# max_connections is set, so the run queue's limit (orchestration/deploy/dagster.yaml) and the
# connections alarm below are numbers of the contract's, not of RDS's memory formula. Static: it takes effect when
# the instance restarts, which a change of its class does.
resource "aws_db_parameter_group" "platform" {
  name   = local.database.identifier
  family = "postgres${local.database.engine_version}"
  parameter {
    name         = "max_connections"
    value        = tostring(local.database.max_connections)
    apply_method = "pending-reboot"
  }
  dynamic "parameter" {
    for_each = local.database.slow_statements.parameters
    content {
      name  = parameter.key
      value = parameter.value
    }
  }
}

# The database's own log, made before RDS would make it without a retention.
resource "aws_cloudwatch_log_group" "database" {
  name              = local.database.log_group
  retention_in_days = local.contract.logs.retention_days
}

resource "aws_db_instance" "platform" {
  identifier                  = local.database.identifier
  engine                      = "postgres"
  engine_version              = local.database.engine_version
  instance_class              = local.database.instance_class
  allocated_storage           = local.database.allocated_storage_gb
  max_allocated_storage       = local.database.max_allocated_storage_gb
  storage_type                = "gp3"
  storage_encrypted           = true
  db_name                     = local.database.name
  username                    = local.database.master_username
  manage_master_user_password = true
  db_subnet_group_name        = aws_db_subnet_group.platform.name
  parameter_group_name        = aws_db_parameter_group.platform.name
  vpc_security_group_ids      = [aws_security_group.database.id]
  publicly_accessible         = false
  # A change here is a reviewed PR whose merge is its moment, not the next maintenance window: a
  # new class restarts the database for minutes, so its PR is merged when no run is in progress.
  apply_immediately          = true
  multi_az                   = local.database.multi_az
  availability_zone          = local.database.multi_az ? null : local.contract.network.egress.nat.zone # Single-AZ: the NAT's zone (contract network.egress.runs_zone_reason)
  backup_retention_period    = local.contract.backup.daily.retention_days
  backup_window              = local.contract.backup.daily.window_utc
  maintenance_window         = local.database.maintenance_window_utc # why both: contract database.windows_reason
  copy_tags_to_snapshot      = true
  auto_minor_version_upgrade = true
  # What the database itself shows (contract database.observability_reason): the operating system every
  # monitoring_interval_seconds, and Performance Insights in Database Insights' Standard mode at its free retention.
  monitoring_interval                   = local.database.monitoring_interval_seconds
  monitoring_role_arn                   = aws_iam_role.rds_monitoring.arn
  performance_insights_enabled          = true
  performance_insights_retention_period = local.database.performance_insights_retention_days
  database_insights_mode                = "standard"
  enabled_cloudwatch_logs_exports       = ["postgresql"] # contract database.slow_statements
  deletion_protection                   = true
  skip_final_snapshot                   = false
  final_snapshot_identifier             = "${local.database.identifier}-final"
  depends_on                            = [aws_cloudwatch_log_group.database]
  lifecycle {
    prevent_destroy = true
  }
  tags = { (local.contract.ci.root.keep_tag) = "true" } # contract ci.root.keep_tag_reason
}

# A static parameter (max_connections) takes effect at the instance's next restart (2026-12-04
# note): a change of the group's values reboots the instance in the apply, once RDS says the group waits for it.
resource "terraform_data" "database_reboot" {
  triggers_replace = aws_db_parameter_group.platform.parameter
  provisioner "local-exec" {
    interpreter = ["bash"]
    command     = "${path.module}/reboot-database.sh"
    environment = {
      REGION      = local.contract.region
      DB_INSTANCE = aws_db_instance.platform.identifier
    }
  }
}

# Enhanced Monitoring's role: RDS assumes it to write the instance's operating-system metrics to CloudWatch Logs
# (RDSOSMetrics), with AWS's managed policy for that and nothing else (RDS user guide, Setting up Enhanced Monitoring).
data "aws_iam_policy_document" "rds_monitoring_assume" {
  statement {
    actions = ["sts:AssumeRole"]
    principals {
      type        = "Service"
      identifiers = ["monitoring.rds.amazonaws.com"]
    }
    condition {
      test     = "StringEquals"
      variable = "aws:SourceAccount"
      values   = [local.contract.account.id]
    }
  }
}

resource "aws_iam_role" "rds_monitoring" {
  name                 = "${local.contract.database.identifier}-rds-monitoring"
  description          = "RDS Enhanced Monitoring of ${local.database.identifier} (contract database.observability_reason)."
  assume_role_policy   = data.aws_iam_policy_document.rds_monitoring_assume.json
  permissions_boundary = local.workload_boundary
}

resource "aws_iam_role_policy_attachment" "rds_monitoring" {
  role       = aws_iam_role.rds_monitoring.name
  policy_arn = "arn:aws:iam::aws:policy/service-role/AmazonRDSEnhancedMonitoringRole"
}

# The database's own role (database-bootstrap.sql): Dagster and its runs connect as it, never as the
# master user. Its secret has the shape Secrets Manager's RDS rotation reads, so rotation can be turned
# on later. The password is generated at apply time and written write-only: it is never in the state.
# A new password: raise secret_string_wo_version and apply. The rollout's bootstrap sets it, then the
# service starts again with it (the service's triggers); a run task reads it when it starts.
resource "aws_secretsmanager_secret" "dagster_database" {
  name        = local.database.app_secret
  description = "The Dagster database's own role (not the RDS master user)."
}

ephemeral "aws_secretsmanager_random_password" "dagster_database" {
  password_length     = 40
  exclude_punctuation = true
}

resource "aws_secretsmanager_secret_version" "dagster_database" {
  secret_id = aws_secretsmanager_secret.dagster_database.id
  secret_string_wo = jsonencode({
    engine   = "postgres"
    host     = aws_db_instance.platform.address
    port     = aws_db_instance.platform.port
    dbname   = local.database.name
    username = local.database.app_username
    password = ephemeral.aws_secretsmanager_random_password.dagster_database.random_password
  })
  secret_string_wo_version = 1
}

data "aws_iam_policy_document" "ecs_tasks_assume" {
  statement {
    actions = ["sts:AssumeRole"]
    principals {
      type        = "Service"
      identifiers = ["ecs-tasks.amazonaws.com"]
    }
    condition {
      test     = "StringEquals"
      variable = "aws:SourceAccount"
      values   = [local.contract.account.id]
    }
  }
}

# What ECS itself needs to start the task: write its logs and read the role's password it injects (only
# the role's: orchestration/tests/test_aws_dagster_secrets.py holds every block but the one-off tasks' to that).
resource "aws_iam_role" "dagster_execution" {
  name                 = "${local.project}-dagster-execution"
  assume_role_policy   = data.aws_iam_policy_document.ecs_tasks_assume.json
  permissions_boundary = local.workload_boundary
}

resource "aws_iam_role_policy_attachment" "dagster_execution" {
  role       = aws_iam_role.dagster_execution.name
  policy_arn = "arn:aws:iam::aws:policy/service-role/AmazonECSTaskExecutionRolePolicy"
}

data "aws_iam_policy_document" "dagster_execution" {
  statement {
    actions   = ["secretsmanager:GetSecretValue"]
    resources = [aws_secretsmanager_secret.dagster_database.arn]
  }
}

resource "aws_iam_role_policy" "dagster_execution" {
  name   = "database-password"
  role   = aws_iam_role.dagster_execution.id
  policy = data.aws_iam_policy_document.dagster_execution.json
}

# What Dagster does: launch and watch its run tasks in this cluster, register their task
# definitions, pass them a role under the run path and nothing else, read a failed run's last log lines, and
# let an operator in by ECS Exec. It reads no job's secret, and no run carries its role.
resource "aws_iam_role" "dagster" {
  name                 = "${local.project}-dagster"
  assume_role_policy   = data.aws_iam_policy_document.ecs_tasks_assume.json
  permissions_boundary = local.workload_boundary
}

data "aws_iam_policy_document" "dagster" {
  statement {
    sid     = "LaunchRunsInThisCluster"
    actions = ["ecs:RunTask"]
    # Only the family EcsRunLauncher registers runs in (every revision): never the database bootstrap,
    # which carries the master user's secret (orchestration/tests/test_aws_dagster_secrets.py).
    resources = ["arn:aws:ecs:${local.contract.region}:${local.contract.account.id}:task-definition/${local.dagster.run_task_definition_prefix}_*"]
    condition {
      test     = "ArnEquals"
      variable = "ecs:cluster"
      values   = [aws_ecs_cluster.platform.arn]
    }
  }
  statement {
    sid       = "WatchAndStopRuns"
    actions   = ["ecs:DescribeTasks", "ecs:StopTask"]
    resources = ["arn:aws:ecs:${local.contract.region}:${local.contract.account.id}:task/${aws_ecs_cluster.platform.name}/*"]
  }
  # RegisterTaskDefinition, DescribeTaskDefinition and the tagging of a task at launch take no resource
  # narrower than "*"; DescribeNetworkInterfaces is how the launcher reads the service task's subnets.
  statement {
    sid = "DeriveRunTaskDefinitions"
    actions = [
      "ecs:RegisterTaskDefinition",
      "ecs:DescribeTaskDefinition",
      "ecs:TagResource",
      "ec2:DescribeNetworkInterfaces",
    ]
    resources = ["*"]
  }
  # A run's task definition names the run execution role and the default run role; a lane's run overrides
  # the task role with its own (ecs/task_overrides). All of them are under the run path, Dagster's own are not.
  statement {
    sid       = "PassRunRoles"
    actions   = ["iam:PassRole"]
    resources = ["arn:aws:iam::${local.contract.account.id}:role${local.contract.ecs.run_role_path}*"]
    condition {
      test     = "StringEquals"
      variable = "iam:PassedToService"
      values   = ["ecs-tasks.amazonaws.com"]
    }
  }
  # Run monitoring quotes a failed run's last lines (dagster-aws get_task_logs): the run family's streams only,
  # never the one-off tasks' or the service's own.
  statement {
    sid       = "ReadRunLogs"
    actions   = ["logs:GetLogEvents"]
    resources = ["${aws_cloudwatch_log_group.dagster.arn}:log-stream:${local.dagster.run_task_definition_prefix}_*"]
  }
  statement {
    sid = "EcsExec"
    actions = [
      "ssmmessages:CreateControlChannel",
      "ssmmessages:CreateDataChannel",
      "ssmmessages:OpenControlChannel",
      "ssmmessages:OpenDataChannel",
    ]
    resources = ["*"]
  }
}

resource "aws_iam_role_policy" "dagster" {
  name   = "dagster"
  role   = aws_iam_role.dagster.id
  policy = data.aws_iam_policy_document.dagster.json
}

# The roles a run task carries, under the contract's run path. The default task
# role has no policy: a run whose lane names no role of its own reaches nothing. Fail closed, so no lane
# has to remember to narrow its run. A lane's own role lives under the same path (collect.tf).
resource "aws_iam_role" "run_default" {
  name                 = "${local.project}-run-default"
  path                 = local.contract.ecs.run_role_path
  assume_role_policy   = data.aws_iam_policy_document.ecs_tasks_assume.json
  permissions_boundary = local.workload_boundary
}

# What ECS needs to start a run task: write its log stream and inject the database role's password, which
# the run's worker writes its events with. Nothing else, no registry: the images are public on GHCR.
resource "aws_iam_role" "run_execution" {
  name                 = "${local.project}-run-execution"
  path                 = local.contract.ecs.run_role_path
  assume_role_policy   = data.aws_iam_policy_document.ecs_tasks_assume.json
  permissions_boundary = local.workload_boundary
}

data "aws_iam_policy_document" "run_execution" {
  statement {
    sid       = "WriteRunLogs"
    actions   = ["logs:CreateLogStream", "logs:PutLogEvents"]
    resources = ["${aws_cloudwatch_log_group.dagster.arn}:log-stream:${local.dagster.run_task_definition_prefix}_*"]
  }
  statement {
    sid       = "InjectTheDatabaseRolePassword"
    actions   = ["secretsmanager:GetSecretValue"]
    resources = [aws_secretsmanager_secret.dagster_database.arn]
  }
}

resource "aws_iam_role_policy" "run_execution" {
  name   = "run-execution"
  role   = aws_iam_role.run_execution.id
  policy = data.aws_iam_policy_document.run_execution.json
}

locals {
  # The database role's password, by reference: a task definition holds the secret's ARN, never the value,
  # and never the master user's. The service and every run task (dagster.yaml's run_launcher) name this one.
  dagster_password = "${aws_secretsmanager_secret.dagster_database.arn}:password::"
  # Where Dagster's storage is: the service, the code servers (code-servers.tf) and every run task.
  dagster_database_environment = [
    { name = "DAGSTER_PG_HOST", value = aws_db_instance.platform.address },
    { name = "DAGSTER_PG_PORT", value = tostring(aws_db_instance.platform.port) },
    { name = "DAGSTER_PG_DB", value = local.database.name },
    { name = "DAGSTER_PG_USERNAME", value = local.database.app_username },
  ]
  # What the service adds: dagster.yaml's run_launcher registers each run's task definition from the
  # DAGSTER_RUN_* names, the log group and the password's reference, and hands the four DAGSTER_PG_* on. A
  # run's image is its location's: the code server reports it (code-servers.tf).
  dagster_environment = [
    { name = "DAGSTER_PG_PASSWORD_SECRET", value = local.dagster_password },
    # The family the launcher registers runs in; the role may start that family only.
    { name = "DAGSTER_RUN_TASK_DEFINITION_PREFIX", value = local.dagster.run_task_definition_prefix },
    { name = "DAGSTER_RUN_TASK_ROLE_ARN", value = aws_iam_role.run_default.arn },
    { name = "DAGSTER_RUN_EXECUTION_ROLE_ARN", value = aws_iam_role.run_execution.arn },
    { name = "DAGSTER_LOG_GROUP", value = aws_cloudwatch_log_group.dagster.name },
  ]
  dagster_secrets = [
    { name = "DAGSTER_PG_PASSWORD", valueFrom = local.dagster_password },
  ]
  dagster_container = {
    image                  = var.dagster_service_image
    essential              = true
    environment            = concat(local.dagster_database_environment, local.dagster_environment)
    secrets                = local.dagster_secrets
    readonlyRootFilesystem = false
    linuxParameters        = { initProcessEnabled = true }
    logConfiguration = {
      logDriver = "awslogs"
      options = {
        awslogs-group         = aws_cloudwatch_log_group.dagster.name
        awslogs-region        = local.contract.region
        awslogs-stream-prefix = "dagster"
      }
    }
  }
}

locals {
  # What each always-on process runs and how its service deploys; the contract's dagster.services names each
  # one and its size, under the same key. Both run the same container settings (local.dagster_container) and
  # roles: the webserver too stops a run's task when an operator terminates it (EcsRunLauncher.terminate).
  dagster_processes = {
    webserver = {
      command = ["dagster-webserver", "-h", "0.0.0.0", "-p", "3000", "-w", local.dagster.workspace]
      healthCheck = {
        command     = ["CMD", "python", "-c", "import urllib.request; urllib.request.urlopen('http://127.0.0.1:3000/server_info', timeout=5)"]
        interval    = 30
        timeout     = 10
        retries     = 3
        startPeriod = 120
      }
      # Any number of webservers may run: a deploy starts the new task before it stops the old one.
      minimum_healthy_percent = 100
      maximum_percent         = 200

      # In the NAT's and the databases' zone, as every one-copy service (main.tf egress_subnets).
      subnets = local.egress_subnets
    }
    daemon = {
      command = ["dagster-daemon", "run", "-w", local.dagster.workspace]
      healthCheck = {
        command     = ["CMD", "python", "-c", file("${path.module}/daemon-check.py")]
        interval    = 60
        timeout     = 30
        retries     = 3
        startPeriod = 180
      }
      # One daemon at a time (a deployment has a single daemon): a deploy stops the old task before it
      # starts the new one.
      minimum_healthy_percent = 0
      maximum_percent         = 100

      # In the NAT's zone (contract network.egress.runs_zone_reason): every run takes the daemon's subnet
      # (dagster.yaml use_current_ecs_task_config) and gives it to the tasks it starts, so what they read from R2
      # and the image registries leaves through the NAT without crossing a zone.
      subnets = local.egress_subnets
    }
  }
}

resource "aws_ecs_task_definition" "dagster" {
  for_each                 = local.dagster.services
  family                   = "${local.project}-dagster-${each.key}"
  requires_compatibilities = ["FARGATE"]
  network_mode             = "awsvpc"
  cpu                      = each.value.cpu
  memory                   = each.value.memory
  execution_role_arn       = aws_iam_role.dagster_execution.arn
  task_role_arn            = aws_iam_role.dagster.arn
  runtime_platform {
    cpu_architecture        = "ARM64"
    operating_system_family = "LINUX"
  }
  container_definitions = jsonencode([
    merge(local.dagster_container, {
      name        = each.key
      command     = local.dagster_processes[each.key].command
      healthCheck = local.dagster_processes[each.key].healthCheck
    }),
  ])
  # The role's secret has its value before a task reads it.
  depends_on = [aws_secretsmanager_secret_version.dagster_database]
}

# Until 2026-11-27 one service (`dagster`) ran both processes in one task. It moves to the daemon's address,
# so the plan replaces it, and a replacement destroys before it creates (no create_before_destroy): AWS
# provider 6.72.0 sets its desired count to 0, deletes it and waits until it is INACTIVE (its task stopping
# or stopped) before the daemon's new service is created, as a deploy of the one daemon does.
moved {
  from = aws_ecs_task_definition.dagster
  to   = aws_ecs_task_definition.dagster["daemon"]
}

moved {
  from = aws_ecs_service.dagster
  to   = aws_ecs_service.dagster["daemon"]
}

moved {
  from = aws_cloudwatch_metric_alarm.dagster_not_running
  to   = aws_cloudwatch_metric_alarm.dagster_not_running["daemon"]
}

resource "aws_ecs_service" "dagster" {
  for_each                           = local.dagster.services
  name                               = each.value.name
  cluster                            = aws_ecs_cluster.platform.id
  task_definition                    = aws_ecs_task_definition.dagster[each.key].arn
  desired_count                      = try(each.value.scaling.min_tasks, 1)
  launch_type                        = each.value.capacity_provider == "FARGATE" ? "FARGATE" : null
  platform_version                   = "LATEST"
  enable_execute_command             = true
  propagate_tags                     = "SERVICE"
  deployment_minimum_healthy_percent = local.dagster_processes[each.key].minimum_healthy_percent
  deployment_maximum_percent         = local.dagster_processes[each.key].maximum_percent
  deployment_circuit_breaker {
    enable   = local.deployment_circuit_breaker.enable
    rollback = local.deployment_circuit_breaker.rollback
  }
  dynamic "capacity_provider_strategy" {
    for_each = each.value.capacity_provider == "FARGATE" ? [] : [each.value.capacity_provider]
    content {
      capacity_provider = capacity_provider_strategy.value
      weight            = 1
    }
  }
  network_configuration {
    subnets          = local.dagster_processes[each.key].subnets
    security_groups  = [aws_security_group.tasks.id]
    assign_public_ip = false
  }
  # The apply waits until the new task runs and fails if ECS rolled the deployment back (AWS provider
  # 6.72.0 waitServiceStable: ROLLBACK_SUCCESSFUL is an error), so a green apply means the new task runs.
  wait_for_steady_state = true
  # ECS injects the password when a task starts: a new password starts the service again, after the
  # bootstrap set it (depends_on below).
  force_new_deployment = true
  triggers = {
    database_password = aws_secretsmanager_secret_version.dagster_database.secret_string_wo_version
  }
  # The rollout migrates first: the service moves to a new task definition only after the bootstrap, the
  # migrate task (foundation-database.tf) and the ledger import (ledger-import.tf) exited 0. Its runs ask for the
  # contract's run capacity (dagster.yaml run_task_kwargs), so the cluster offers it first.
  depends_on = [terraform_data.database_migrate, terraform_data.ledger_import, aws_ecs_cluster_capacity_providers.platform]
  # One daemon; the webserver starts at its scaling's minimum, then Application Auto Scaling sets its count within the
  # contract's bounds (autoscaling.tf), so no apply resets it. A new capacity provider replaces the service: ECS does
  # not move a service from the Fargate launch type to a Fargate capacity provider in place (UpdateService's valid
  # transitions).
  lifecycle {
    ignore_changes       = [desired_count]
    replace_triggered_by = [terraform_data.service_capacity[each.key]]
  }
}

# Each Dagster service's capacity provider (contract ecs.service_capacity_reason), so a change of it replaces the
# service.
resource "terraform_data" "service_capacity" {
  for_each = local.dagster.services
  input    = each.value.capacity_provider
}

resource "aws_sns_topic" "alarms" {
  name = local.contract.alarms.topic
}

# Who may publish: the account's own principals (SNS's default owner statement, as the topic had it) and the AWS
# services of contract alarms.service_publishers, only on this account's behalf (aws:SourceAccount).
data "aws_iam_policy_document" "alarms_topic" {
  statement {
    sid = "TheAccountsOwnPrincipals"
    actions = ["SNS:GetTopicAttributes", "SNS:SetTopicAttributes", "SNS:AddPermission", "SNS:RemovePermission",
    "SNS:DeleteTopic", "SNS:Subscribe", "SNS:ListSubscriptionsByTopic", "SNS:Publish"]
    resources = [aws_sns_topic.alarms.arn]
    principals {
      type        = "AWS"
      identifiers = ["*"]
    }
    condition {
      test     = "StringEquals"
      variable = "AWS:SourceOwner"
      values   = [local.contract.account.id]
    }
  }
  statement {
    sid       = "TheAccountsServicesTellIt"
    actions   = ["sns:Publish"]
    resources = [aws_sns_topic.alarms.arn]
    principals {
      type        = "Service"
      identifiers = local.contract.alarms.service_publishers
    }
    condition {
      test     = "StringEquals"
      variable = "aws:SourceAccount"
      values   = [local.contract.account.id]
    }
  }
}

resource "aws_sns_topic_policy" "alarms" {
  arn    = aws_sns_topic.alarms.arn
  policy = data.aws_iam_policy_document.alarms_topic.json
}

# ECS publishes a running service's CPU every minute; with no task there is no datapoint, which counts
# as breaching. So an alarm fires when its process has had no task for the contract's window, whatever stopped it:
# every one of that many one-minute periods (alarms.not_running), longer than a deploy's stop.
resource "aws_cloudwatch_metric_alarm" "dagster_not_running" {
  for_each            = local.dagster.services
  alarm_name          = "${local.project}-dagster-${each.key}-not-running"
  alarm_description   = "The Dagster ${each.key} (service ${each.value.name}) has had no running task for ${local.contract.alarms.not_running.window_minutes} minutes."
  namespace           = "AWS/ECS"
  metric_name         = "CPUUtilization"
  dimensions          = { ClusterName = aws_ecs_cluster.platform.name, ServiceName = aws_ecs_service.dagster[each.key].name }
  statistic           = "SampleCount"
  period              = 60
  evaluation_periods  = local.contract.alarms.not_running.window_minutes
  datapoints_to_alarm = local.contract.alarms.not_running.window_minutes
  threshold           = 1
  comparison_operator = "LessThanThreshold"
  treat_missing_data  = "breaching"
}

# Every always-on service near its task size (contract alarms.near_limit): memory above its share
# for 15 minutes, before the kernel kills the task, and CPU above its share for 15 minutes, before the throttled
# process falls behind. One alarm a resource over every ECS service of the account, both stacks' and any new one, by a
# Metrics Insights query grouped by cluster and service (a multi time series alarm: each service is a contributor with
# its own state, CloudWatch user guide, Create a fleet monitoring alarm using multiple time series), so no list of
# services is kept and none is left out (W147, owner 2026-12-16: structure before rules). One container per task, so
# a service's metric is its process's; a one-off task is no service and has no such series.
locals {
  near_limit = {
    memory = { query = "SELECT MAX(MemoryUtilization) FROM SCHEMA(\"AWS/ECS\", ClusterName, ServiceName) GROUP BY ClusterName, ServiceName ORDER BY MAX() DESC", percent = local.contract.alarms.near_limit.memory_percent }
    cpu    = { query = "SELECT AVG(CPUUtilization) FROM SCHEMA(\"AWS/ECS\", ClusterName, ServiceName) GROUP BY ClusterName, ServiceName ORDER BY AVG() DESC", percent = local.contract.alarms.near_limit.cpu_percent }
  }
}

# The alarm enters ALARM once, with its first service, and a second service would say nothing. Each
# service that crosses sends its own contributor event, and the rule below names it in the channel.
resource "aws_cloudwatch_metric_alarm" "near_limit" {
  for_each            = local.near_limit
  alarm_name          = "${local.project}-services-${each.key}-near-limit"
  alarm_description   = "An ECS service has used over ${each.value.percent} % of its task's ${each.key} for 15 minutes (the contributor names it): measure it and raise its size in the contract."
  evaluation_periods  = 3
  threshold           = each.value.percent
  comparison_operator = "GreaterThanThreshold"
  treat_missing_data  = "missing"
  metric_query {
    id          = "services"
    expression  = each.value.query
    period      = 300
    return_data = true
  }
}

resource "aws_cloudwatch_event_rule" "near_limit_contributor" {
  name        = "${local.contract.alarms.topic}-near-limit-service"
  description = "A service crossed its near-limit share (a contributor of a near_limit alarm went to ALARM)."
  event_pattern = jsonencode({
    source        = ["aws.cloudwatch"]
    "detail-type" = ["CloudWatch Alarm Contributor State Change"]
    resources     = [for alarm in aws_cloudwatch_metric_alarm.near_limit : alarm.arn]
    detail        = { state = { value = ["ALARM"] } }
  })
}

resource "aws_cloudwatch_event_target" "near_limit_contributor" {
  rule     = aws_cloudwatch_event_rule.near_limit_contributor.name
  arn      = aws_sns_topic.alarms.arn
  role_arn = aws_iam_role.alarm_ok.arn
  input_transformer {
    input_paths = {
      alarm   = "$.detail.alarmName", time = "$.detail.state.timestamp",
      cluster = "$.detail.alarmContributor.attributes.ClusterName", service = "$.detail.alarmContributor.attributes.ServiceName"
    }
    # A literal template, as alarm_state's (names and time only: the topic carries metadata only).
    input_template = <<-EOT
      {"version": "1.0", "source": "custom", "content": {"textType": "client-markdown", "title": "Near limit: <service>", "description": "The service <service> (cluster <cluster>) crossed <alarm> at <time>: measure it and raise its size in the contract."}}
    EOT
  }
}

# A sensor whose ticks keep failing sends nothing, and nothing said so: from 2026-12-10 19:50Z the lane incident
# sensor's tick ran past its 60 s every minute for 11 hours (W136). The daemon logs one line for each failed tick of
# any sensor (dagster/_daemon/sensor.py, "Sensor daemon caught an error for sensor <name>"); this counts them, and the
# alarm fires when some failed in every 5 minutes of the contract's window (alarms.sensor_ticks_failing), longer than a
# code server's restart in a deploy. The log line names the sensor.
resource "aws_cloudwatch_log_metric_filter" "sensor_tick_failed" {
  name           = "${local.project}-dagster-sensor-tick-failed"
  log_group_name = aws_cloudwatch_log_group.dagster.name
  pattern        = "\"Sensor daemon caught an error for sensor\""
  metric_transformation {
    name          = local.contract.alarms.sensor_ticks_failing.metric
    namespace     = local.contract.alarms.sensor_ticks_failing.namespace
    value         = "1"
    default_value = "0"
  }
}

resource "aws_cloudwatch_metric_alarm" "sensor_ticks_failing" {
  alarm_name          = "${local.project}-dagster-sensor-ticks-failing"
  alarm_description   = "A Dagster sensor's ticks have failed in every 5 minutes for ${local.contract.alarms.sensor_ticks_failing.window_minutes} minutes: a failing sensor sends nothing. The daemon's log (${aws_cloudwatch_log_group.dagster.name}, \"Sensor daemon caught an error for sensor\") names it."
  namespace           = local.contract.alarms.sensor_ticks_failing.namespace
  metric_name         = aws_cloudwatch_log_metric_filter.sensor_tick_failed.metric_transformation[0].name
  statistic           = "Sum"
  period              = 300
  evaluation_periods  = local.contract.alarms.sensor_ticks_failing.window_minutes / 5
  datapoints_to_alarm = local.contract.alarms.sensor_ticks_failing.window_minutes / 5
  threshold           = 1
  comparison_operator = "GreaterThanOrEqualToThreshold"
  treat_missing_data  = "notBreaching"
}

# An ERROR line of a service that answers people, and the outbox's own line in Dagster's group (contract
# alarms.logged_errors): each is one alarm, named after the service. A new service's group belongs here.
locals {
  logged_errors = {
    staff       = { group = aws_cloudwatch_log_group.staff.name, pattern = "\"ERROR\"" }
    listing-api = { group = aws_cloudwatch_log_group.listing_api.name, pattern = "\"ERROR\"" }
    member-api  = { group = aws_cloudwatch_log_group.member_api.name, pattern = "\"ERROR\"" }
    data-api    = { group = aws_cloudwatch_log_group.data_api.name, pattern = "\"ERROR\"" }
    identity    = { group = aws_cloudwatch_log_group.identity.name, pattern = "\"ERROR\"" }
    # Its web server names no level: Next 16.4.6 writes a fault as "⨯ Error: ..." and one of proxy.ts, which every
    # request passes, as "Error: ..." (run and read 2026-12-23). An expression, so it finds a TypeError's too.
    gongzzang = { group = aws_cloudwatch_log_group.gongzzang.name, pattern = "%ERROR|Error:%" }
    # foundation-outbox worker.rs: an event set aside after its last retry.
    outbox = { group = aws_cloudwatch_log_group.dagster.name, pattern = "\"outbox event reached max retries\"" }
  }
}

resource "aws_cloudwatch_log_metric_filter" "logged_errors" {
  for_each       = local.logged_errors
  name           = "${local.project}-${each.key}-logged-errors"
  log_group_name = each.value.group
  pattern        = each.value.pattern
  metric_transformation {
    namespace = "${local.project}/logged-errors"
    name      = each.key
    value     = "1"
  }
}

resource "aws_cloudwatch_metric_alarm" "logged_errors" {
  for_each            = local.logged_errors
  alarm_name          = "${local.project}-${each.key}-logged-an-error"
  alarm_description   = "A line with ${trim(each.value.pattern, "%\"")} in ${each.value.group}: read it there (prod-check logs-query). OK means no new line, not that what failed was done."
  namespace           = "${local.project}/logged-errors"
  metric_name         = aws_cloudwatch_log_metric_filter.logged_errors[each.key].metric_transformation[0].name
  statistic           = "Sum"
  period              = local.contract.alarms.logged_errors.period_seconds
  evaluation_periods  = 1
  threshold           = 1
  comparison_operator = "GreaterThanOrEqualToThreshold"
  treat_missing_data  = "notBreaching"
}

# What only a person raises (contract alarms.database.load, the catalog's database alarms on the same list): the disk
# at its ceiling, CPU, surplus credits and latency. A full disk stops Dagster and every collector at once.
resource "aws_cloudwatch_metric_alarm" "database_load" {
  for_each            = local.contract.alarms.database.load
  alarm_name          = "${local.project}-database-${each.key}"
  alarm_description   = "The platform database ${each.value.why}: ${each.value.then}."
  namespace           = "AWS/RDS"
  metric_name         = each.value.metric
  dimensions          = { DBInstanceIdentifier = aws_db_instance.platform.identifier }
  statistic           = startswith(each.value.statistic, "p") ? null : each.value.statistic
  extended_statistic  = startswith(each.value.statistic, "p") ? each.value.statistic : null
  period              = each.value.period_seconds
  evaluation_periods  = each.value.periods
  datapoints_to_alarm = each.value.periods
  threshold           = each.value.threshold
  comparison_operator = each.value.operator
  treat_missing_data  = each.value.missing
}

moved {
  from = aws_cloudwatch_metric_alarm.database_storage_low
  to   = aws_cloudwatch_metric_alarm.database_load["storage-low"]
}

# Statements past the contract's log_min_duration_statement, counted from the database's log (contract
# database.slow_statements). The log names each one, without its values.
resource "aws_cloudwatch_log_metric_filter" "slow_statements" {
  name           = "${local.project}-database-slow-statements"
  log_group_name = aws_cloudwatch_log_group.database.name
  pattern        = "\"LOG:  duration:\""
  metric_transformation {
    namespace = "${local.project}/database"
    name      = "SlowStatements"
    value     = "1"
    unit      = "Count"
  }
}

resource "aws_cloudwatch_metric_alarm" "slow_statements" {
  alarm_name          = "${local.project}-database-slow-statements"
  alarm_description   = "The platform database had ${local.database.slow_statements.alarm.count} or more slow statements in each of ${local.database.slow_statements.alarm.periods} periods of ${local.database.slow_statements.alarm.period_seconds} s: ${aws_cloudwatch_log_group.database.name} names them."
  namespace           = "${local.project}/database"
  metric_name         = aws_cloudwatch_log_metric_filter.slow_statements.metric_transformation[0].name
  statistic           = "Sum"
  period              = local.database.slow_statements.alarm.period_seconds
  evaluation_periods  = local.database.slow_statements.alarm.periods
  datapoints_to_alarm = local.database.slow_statements.alarm.periods
  threshold           = local.database.slow_statements.alarm.count
  comparison_operator = "GreaterThanOrEqualToThreshold"
  treat_missing_data  = "notBreaching"
}

# The run queue's limit is computed from max_connections and the measured connections of the service and of a
# run, and the class from the measured memory (§5): these say when a measurement no longer holds, before a run is
# refused a connection or the database swaps (2026-11-27..12-02 on db.t4g.micro: 61 MiB freeable, 229 MiB
# swapped, and nothing alarmed).
resource "aws_cloudwatch_metric_alarm" "database" {
  for_each = {
    connections = {
      metric    = "DatabaseConnections", statistic = "Maximum", operator = "GreaterThanThreshold"
      threshold = floor(local.database.max_connections * local.contract.alarms.database.connections_percent / 100)
      why       = "connections are above ${local.contract.alarms.database.connections_percent}% of its max_connections (${local.database.max_connections})"
    }
    memory = {
      metric    = "FreeableMemory", statistic = "Minimum", operator = "LessThanThreshold"
      threshold = local.contract.alarms.database.freeable_memory_floor_mb * 1024 * 1024
      why       = "freeable memory is below ${local.contract.alarms.database.freeable_memory_floor_mb} MB"
    }
  }
  alarm_name          = "${local.project}-database-${each.key}"
  alarm_description   = "The platform database's ${each.value.why}."
  namespace           = "AWS/RDS"
  metric_name         = each.value.metric
  dimensions          = { DBInstanceIdentifier = aws_db_instance.platform.identifier }
  statistic           = each.value.statistic
  period              = 60
  evaluation_periods  = local.contract.alarms.database.window_minutes
  datapoints_to_alarm = local.contract.alarms.database.window_minutes
  threshold           = each.value.threshold
  comparison_operator = each.value.operator
  treat_missing_data  = "missing"
}

# Every alarm's ALARM, and its OK after an ALARM, take this one way to Slack (contract alarms.route_reason): no alarm has
# an action of its own. CloudWatch sends every state change of every alarm of the account to EventBridge and guarantees
# it; this rule publishes a Chatbot custom notification (names, states and time only: the topic carries metadata only)
# through its own role. It names no alarm and no stack: a new alarm is told from the day it is made. Left out are the
# alarms Application Auto Scaling makes for itself (they scale, nobody acts on them) and, going into ALARM, the
# near-limit alarms, whose contributor rule above names each service.
resource "aws_cloudwatch_event_rule" "alarm_state" {
  name        = "${local.contract.alarms.topic}-state"
  description = "An alarm of the account went into ALARM, or from ALARM to OK."
  event_pattern = jsonencode({
    source        = ["aws.cloudwatch"]
    "detail-type" = ["CloudWatch Alarm State Change"]
    detail = {
      "$or" = [
        { alarmName = [{ "anything-but" = { wildcard = ["TargetTracking-*", "*-near-limit"] } }], state = { value = ["ALARM"] } },
        { alarmName = [{ "anything-but" = { wildcard = "TargetTracking-*" } }], previousState = { value = ["ALARM"] }, state = { value = ["OK"] } },
      ]
    }
  })
}

data "aws_iam_policy_document" "events_assume" {
  statement {
    actions = ["sts:AssumeRole"]
    principals {
      type        = "Service"
      identifiers = ["events.amazonaws.com"]
    }
    condition {
      test     = "StringEquals"
      variable = "aws:SourceAccount"
      values   = [local.contract.account.id]
    }
  }
}

resource "aws_iam_role" "alarm_ok" {
  name                 = "${local.contract.alarms.topic}-ok"
  assume_role_policy   = data.aws_iam_policy_document.events_assume.json
  permissions_boundary = local.workload_boundary
}

data "aws_iam_policy_document" "alarm_ok" {
  statement {
    actions   = ["sns:Publish"]
    resources = [aws_sns_topic.alarms.arn]
  }
}

resource "aws_iam_role_policy" "alarm_ok" {
  name   = "publish"
  role   = aws_iam_role.alarm_ok.id
  policy = data.aws_iam_policy_document.alarm_ok.json
}

resource "aws_cloudwatch_event_target" "alarm_state" {
  rule     = aws_cloudwatch_event_rule.alarm_state.name
  arn      = aws_sns_topic.alarms.arn
  role_arn = aws_iam_role.alarm_ok.arn
  input_transformer {
    input_paths = {
      alarm = "$.detail.alarmName", was = "$.detail.previousState.value", state = "$.detail.state.value"
      time  = "$.detail.state.timestamp"
    }
    # A literal template: jsonencode escapes the angle brackets of a placeholder (as backslash u003c), and EventBridge would
    # not substitute it. It does not escape the values, so an alarm's reason or description, which may hold a quote,
    # stays out.
    input_template = <<-EOT
      {"version": "1.0", "source": "custom", "content": {"textType": "client-markdown", "title": "<state>: <alarm>", "description": "The alarm <alarm> went from <was> to <state> at <time>."}}
    EOT
  }
}

# CloudFront's metrics, so their alarms, are in us-east-1 alone (infra/cdn's front alarm). Their state changes go to this
# Region's bus, where the rule above tells them like any other alarm's.
resource "aws_cloudwatch_event_rule" "alarm_state_global" {
  region      = "us-east-1"
  name        = "${local.contract.alarms.topic}-state"
  description = "Every alarm's state change in this Region goes to the bus of ${local.contract.region}, which tells it."
  event_pattern = jsonencode({
    source        = ["aws.cloudwatch"]
    "detail-type" = ["CloudWatch Alarm State Change"]
  })
}

data "aws_iam_policy_document" "alarm_relay" {
  statement {
    actions   = ["events:PutEvents"]
    resources = ["arn:aws:events:${local.contract.region}:${local.contract.account.id}:event-bus/default"]
  }
}

resource "aws_iam_role" "alarm_relay" {
  name                 = "${local.contract.alarms.topic}-relay"
  assume_role_policy   = data.aws_iam_policy_document.events_assume.json
  permissions_boundary = local.workload_boundary
}

resource "aws_iam_role_policy" "alarm_relay" {
  name   = "relay"
  role   = aws_iam_role.alarm_relay.id
  policy = data.aws_iam_policy_document.alarm_relay.json
}

resource "aws_cloudwatch_event_target" "alarm_state_global" {
  region   = "us-east-1"
  rule     = aws_cloudwatch_event_rule.alarm_state_global.name
  arn      = "arn:aws:events:${local.contract.region}:${local.contract.account.id}:event-bus/default"
  role_arn = aws_iam_role.alarm_relay.arn
}

output "ecs_cluster" {
  value = aws_ecs_cluster.platform.name
}

output "dagster_services" {
  value = { for process, service in aws_ecs_service.dagster : process => service.name }
}

output "alarm_topic_arn" {
  value = aws_sns_topic.alarms.arn
}
