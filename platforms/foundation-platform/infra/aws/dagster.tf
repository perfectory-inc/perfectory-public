# Dagster on AWS: its cluster, its always-on services (the webserver and the daemon, each its own), the roles its run
# tasks may carry, and the alarms that say one is not running. Its database is infra/aws-base platform-database.tf's. Names and sizes
# are the contract's (config/aws-platform.contract.json: ecs, dagster, alarms); the images are
# named by scripts/deploy/images.py at apply time. Collectors move in from A2, one at a time.

variable "dagster_image" {
  description = "The release's AWS code-location image. The service runs it, and every run task Dagster launches runs it too."
  type        = string
  validation {
    condition     = can(regex("^${local.image_registry}code-location:[0-9a-f]{20}$", var.dagster_image))
    error_message = "The image is this account's private registry's own, by the tag that hashes what it is made of (scripts/deploy/images.py)."
  }
}

variable "maintenance_image" {
  description = "The release's maintenance Spark image (the stock Spark image with Iceberg's runtime, Dagster Pipes and the procedure program); null: no Spark task definition."
  type        = string
  default     = null
  validation {
    condition     = var.maintenance_image == null || can(regex("^${local.image_registry}maintenance:[0-9a-f]{20}$", var.maintenance_image))
    error_message = "The image is this account's private registry's own, by the tag that hashes what it is made of (scripts/deploy/images.py)."
  }
}

variable "matching_image" {
  description = "The release's masked-lot training image (Splink on DuckDB, Dagster Pipes and the training program); null: no matching task definition."
  type        = string
  default     = null
  validation {
    condition     = var.matching_image == null || can(regex("^${local.image_registry}matching:[0-9a-f]{20}$", var.matching_image))
    error_message = "The image is this account's private registry's own, by the tag that hashes what it is made of (scripts/deploy/images.py)."
  }
}

variable "dagster_service_image" {
  description = "The release's AWS Dagster image (the webserver and the daemon: Dagster, its instance and workspace files, no location's code). It changes only when its inputs do, so a code release leaves the service running."
  type        = string
  validation {
    condition     = can(regex("^${local.image_registry}dagster:[0-9a-f]{20}$", var.dagster_service_image))
    error_message = "The image is this account's private registry's own, by the tag that hashes what it is made of (scripts/deploy/images.py)."
  }
}

variable "runtime_image" {
  description = "The release's AWS runtime image: the staff API runs from it. infra/aws-base migrates with the same one."
  type        = string
  validation {
    condition     = can(regex("^${local.image_registry}runtime:[0-9a-f]{20}$", var.runtime_image))
    error_message = "The image is this account's private registry's own, by the tag that hashes what it is made of (scripts/deploy/images.py)."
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
    resources = [data.aws_secretsmanager_secret.dagster_database.arn]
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
# the run's worker writes its events with. Its image is pulled with image-pull.tf.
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
    resources = [data.aws_secretsmanager_secret.dagster_database.arn]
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
  dagster_password = "${data.aws_secretsmanager_secret.dagster_database.arn}:password::"
  # Where Dagster's storage is: the service, the code servers (code-servers.tf) and every run task.
  dagster_database_environment = [
    { name = "DAGSTER_PG_HOST", value = data.aws_db_instance.platform.address },
    { name = "DAGSTER_PG_PORT", value = tostring(data.aws_db_instance.platform.port) },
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
  # one and its size, under the same key. Both run the same container settings (local.dagster_container, with what
  # the process alone is told) and roles: the webserver too stops a run's task when an operator terminates it
  # (EcsRunLauncher.terminate).
  dagster_processes = {
    webserver = {
      command     = ["dagster-webserver", "-h", "0.0.0.0", "-p", "3000", "-w", local.dagster.workspace]
      environment = []
      healthCheck = {
        command     = ["CMD", "bash", "-c", format(local.http_health, 3000, "/server_info")]
        interval    = 30
        timeout     = 10
        retries     = 3
        startPeriod = 120
      }
      # Any number of webservers may run: a deploy starts the new task before it stops the old one.
      minimum_healthy_percent = 100
      maximum_percent         = 200

      # In the NAT's and the databases' zone, as every one-copy service (base.tf egress_subnets).
      subnets = local.egress_subnets
    }
    daemon = {
      command = ["dagster-daemon", "run", "-w", local.dagster.workspace]
      # How many connections it keeps (orchestration/foundation_dagster/daemon_storage.py); no other process is told.
      environment = [{ name = "DAGSTER_DAEMON_PG_CONNECTIONS", value = tostring(local.contract.database.connection_budget.clients.dagster_daemon.per_task) }]
      healthCheck = {
        command = ["CMD", "python", "-c", file("${path.module}/daemon-check.py")]
        # ECS's longest: each check starts a Python and a connection of its own, and a heartbeat is late after 30 minutes.
        interval    = 300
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
      environment = concat(local.dagster_container.environment, local.dagster_processes[each.key].environment)
      healthCheck = local.dagster_processes[each.key].healthCheck
    }),
  ])
  # The role's secret has its value before a task reads it.
}

# A new Dagster brings its database to its tables before a service of it starts, as a process of the instance like the
# webserver (pre-deploy.sh); a failed one stays tainted and the next apply runs it again.
resource "terraform_data" "dagster_migrate" {
  triggers_replace = var.dagster_service_image
  provisioner "local-exec" {
    interpreter = ["bash"]
    command     = "${path.module}/../aws-base/pre-deploy.sh"
    environment = merge(local.one_off_run_environment, {
      TASK_DEFINITION = "${aws_ecs_task_definition.dagster["webserver"].family}:${aws_ecs_task_definition.dagster["webserver"].revision}"
      OVERRIDES = jsonencode({ containerOverrides = [{
        name    = "webserver"
        command = ["python", "-c", file("${path.module}/dagster-migrate.py")]
      }] })
    })
  }
  depends_on = [aws_iam_role_policy.dagster_execution]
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
    security_groups  = [data.aws_security_group.tasks.id]
    assign_public_ip = false
  }
  # The apply waits until the new task runs and fails if ECS rolled the deployment back (AWS provider
  # 6.72.0 waitServiceStable: ROLLBACK_SUCCESSFUL is an error), so a green apply means the new task runs.
  wait_for_steady_state = true
  # ECS injects the password when a task starts: a new password starts the service again, after the
  # base stack's bootstrap set it.
  force_new_deployment = true
  triggers = {
    database_password = local.database.password_versions.dagster_database
  }
  # The base stack, applied before this one, has migrated the platform's database. The runs ask for the
  # contract's run capacity (dagster.yaml run_task_kwargs), so the cluster offers it first.
  depends_on = [aws_ecs_cluster_capacity_providers.platform, terraform_data.dagster_migrate]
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
  arn      = data.aws_sns_topic.alarms.arn
  role_arn = data.aws_iam_role.alarm_ok.arn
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

# An ERROR line of a service that answers people (contract alarms.logged_errors): each is one alarm, named after the
# service. A new service's group belongs here.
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

output "ecs_cluster" {
  value = aws_ecs_cluster.platform.name
}

output "dagster_services" {
  value = { for process, service in aws_ecs_service.dagster : process => service.name }
}
