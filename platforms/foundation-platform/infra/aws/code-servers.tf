# Dagster's code locations on AWS: one ECS service per
# location, each a gRPC code server (`dagster code-server start`) from that location's image, the layout of
# Dagster's own ECS deployment guide. The webserver and the daemon (dagster.tf) reach a location by its name in
# a private DNS namespace (Cloud Map) and run an image of their own that changes only with Dagster's version
# and instance files, so a code release restarts the code server alone and the daemon's schedules keep their
# ticks. The code server reports its image to the run launcher (DAGSTER_CURRENT_IMAGE), so a run task runs its
# location's image. Locations are the contract's (dagster.code_locations); no location is named here.

locals {
  code_locations = local.dagster.code_locations
}

resource "aws_service_discovery_service" "code_location" {
  for_each = local.code_locations
  name     = each.key
  dns_config {
    namespace_id   = data.aws_service_discovery_dns_namespace.platform.id
    routing_policy = "MULTIVALUE"
    dns_records {
      type = "A"
      ttl  = 10
    }
  }
  # ECS registers a task once it runs and deregisters it when it stops; the container's own health check
  # decides when it runs. No health_check_custom_config: Cloud Map stores none for an empty block, so the
  # plan replaced the service on every apply, and a registered service cannot be deleted.
}

# The webserver and the daemon call the code servers; both are in the tasks' security group, which still
# lets nothing in from outside it. The run tasks are in it too (EcsRunLauncher copies the daemon's subnet and
# groups; its run_task_kwargs take only literal ids, which the image cannot know), so a run can reach a code
# server's port. What that gives it: the code server's role, which may only publish to the alarm topic; a run
# already holds the Dagster database role it shares with the code server. A group of the runs' own needs the
# run network named at deploy time (W107 report, not decided here).
resource "aws_vpc_security_group_ingress_rule" "code_servers" {
  for_each                     = local.code_locations
  security_group_id            = data.aws_security_group.tasks.id
  ip_protocol                  = "tcp"
  from_port                    = each.value.port
  to_port                      = each.value.port
  referenced_security_group_id = data.aws_security_group.tasks.id
}

resource "aws_vpc_security_group_egress_rule" "code_servers" {
  for_each                     = local.code_locations
  security_group_id            = data.aws_security_group.tasks.id
  ip_protocol                  = "tcp"
  from_port                    = each.value.port
  to_port                      = each.value.port
  referenced_security_group_id = data.aws_security_group.tasks.id
}

# What a code server does with AWS: its sensors publish metadata-only notifications to the alarm topic
# (orchestration/foundation_dagster/alerts.py), one of them counts the inquiries that wait, and the sweep deletes a database restored for a lane's run whose expiry passed
# (restored_database_sweep). Nothing else; no run carries this role.
resource "aws_iam_role" "code_server" {
  name                 = "${local.project}-code-server"
  assume_role_policy   = data.aws_iam_policy_document.ecs_tasks_assume.json
  permissions_boundary = local.workload_boundary
}

data "aws_iam_policy_document" "code_server" {
  statement {
    sid       = "PublishAlarms"
    actions   = ["sns:Publish"]
    resources = [data.aws_sns_topic.alarms.arn]
  }
  # When each inquiry came (orchestration/foundation_dagster/staff_waiting.py): the names of the mails and never a mail.
  statement {
    sid       = "ListTheInquiries"
    actions   = ["s3:ListBucket"]
    resources = [aws_s3_bucket.inquiries.arn]
    condition {
      test     = "StringLike"
      variable = "s3:prefix"
      values   = ["${local.inquiry.prefix}*"]
    }
  }
  # The sweep of restored databases (orchestration/foundation_dagster/restored_database.py): it lists the instances and
  # deletes only those under the restored prefix; which have expired is their tag's to say.
  dynamic "statement" {
    for_each = length(local.restored_lanes) > 0 ? [1] : []
    content {
      sid       = "ListTheDatabases"
      actions   = ["rds:DescribeDBInstances"]
      resources = ["*"]
    }
  }
  dynamic "statement" {
    for_each = length(local.restored_lanes) > 0 ? [1] : []
    content {
      sid       = "DeleteExpiredRestoredDatabases"
      actions   = ["rds:DeleteDBInstance"]
      resources = [local.restored_instances]
    }
  }
  # The observed sources' tokens (contract collect.observed_sources, W135): a sensor reads the store's head with it.
  dynamic "statement" {
    for_each = length(local.observer_slots) > 0 ? [1] : []
    content {
      sid       = "ReadTheObservedSourcesTokens"
      actions   = ["secretsmanager:GetSecretValue"]
      resources = local.observer_slots
    }
  }
}

locals {
  observer_slots = [for name, secret in local.source_secrets : aws_secretsmanager_secret.source[name].arn if secret.code_server]
}

resource "aws_iam_role_policy" "code_server" {
  name   = "code-server"
  role   = aws_iam_role.code_server.id
  policy = data.aws_iam_policy_document.code_server.json
}

# What ECS needs to start a code server: the Dagster database role's password (its sensors read the instance with it,
# as the webserver and the daemon do) and the run-now requests reader's (the sensor operator_run_now), which no other
# task's execution role injects.
resource "aws_iam_role" "code_server_execution" {
  name                 = "${local.project}-code-server-execution"
  assume_role_policy   = data.aws_iam_policy_document.ecs_tasks_assume.json
  permissions_boundary = local.workload_boundary
}

resource "aws_iam_role_policy_attachment" "code_server_execution" {
  role       = aws_iam_role.code_server_execution.name
  policy_arn = "arn:aws:iam::aws:policy/service-role/AmazonECSTaskExecutionRolePolicy"
}

data "aws_iam_policy_document" "code_server_execution" {
  statement {
    actions   = ["secretsmanager:GetSecretValue"]
    resources = [data.aws_secretsmanager_secret.dagster_database.arn, data.aws_secretsmanager_secret.foundation_operator_requests.arn]
  }
}

resource "aws_iam_role_policy" "code_server_execution" {
  name   = "database-passwords"
  role   = aws_iam_role.code_server_execution.id
  policy = data.aws_iam_policy_document.code_server_execution.json
}

resource "aws_ecs_task_definition" "code_server" {
  for_each                 = local.code_locations
  family                   = "${local.project}-code-${each.key}"
  requires_compatibilities = ["FARGATE"]
  network_mode             = "awsvpc"
  cpu                      = each.value.cpu
  memory                   = each.value.memory
  # The Dagster database role's password, which its sensors read the instance with (infra/aws-base platform-database.tf), and the run-now
  # requests reader's.
  execution_role_arn = aws_iam_role.code_server_execution.arn
  task_role_arn      = aws_iam_role.code_server.arn
  runtime_platform {
    cpu_architecture        = "ARM64"
    operating_system_family = "LINUX"
  }
  container_definitions = jsonencode([{
    name      = "code-server"
    image     = var.dagster_image
    essential = true
    command = ["dagster", "code-server", "start", "--host", "0.0.0.0", "--port", tostring(each.value.port),
    "--python-file", each.value.python_file, "--location-name", each.key]
    environment = concat(local.dagster_database_environment, [
      { name = "DAGSTER_CURRENT_IMAGE", value = var.dagster_image },
      { name = "DAGSTER_ALARM_TOPIC_ARN", value = data.aws_sns_topic.alarms.arn },
      # The console's run-now requests (operator_requests.py): the ledger's reader, which may SELECT that one table.
      { name = "FOUNDATION_PLATFORM_OPERATOR_REQUESTS_HOST", value = data.aws_db_instance.platform.address },
      { name = "FOUNDATION_PLATFORM_OPERATOR_REQUESTS_PORT", value = tostring(data.aws_db_instance.platform.port) },
      { name = "FOUNDATION_PLATFORM_OPERATOR_REQUESTS_DB", value = local.foundation.name },
      { name = "FOUNDATION_PLATFORM_OPERATOR_REQUESTS_USER", value = local.foundation.operator_requests_username },
    ])
    secrets = concat(local.dagster_secrets, [
      { name = "FOUNDATION_PLATFORM_OPERATOR_REQUESTS_PASSWORD", valueFrom = "${data.aws_secretsmanager_secret.foundation_operator_requests.arn}:password::" },
    ])
    readonlyRootFilesystem = false
    linuxParameters        = { initProcessEnabled = true }
    healthCheck = {
      command     = ["CMD", "python", "-c", file("${path.module}/code-server-check.py"), tostring(each.value.port)]
      interval    = 30
      timeout     = 10
      retries     = 3
      startPeriod = 240
    }
    logConfiguration = {
      logDriver = "awslogs"
      options = {
        awslogs-group         = aws_cloudwatch_log_group.dagster.name
        awslogs-region        = local.contract.region
        awslogs-stream-prefix = "code-${each.key}"
      }
    }
  }])
}

resource "aws_ecs_service" "code_server" {
  for_each               = local.code_locations
  name                   = "code-${each.key}"
  cluster                = aws_ecs_cluster.platform.id
  task_definition        = aws_ecs_task_definition.code_server[each.key].arn
  desired_count          = 1
  launch_type            = each.value.capacity_provider == "FARGATE" ? "FARGATE" : null
  platform_version       = "LATEST"
  enable_execute_command = false
  propagate_tags         = "SERVICE"
  # One code server at a time: the old one stops before the new one starts, as Dagster's own ECS example has it
  # (examples/deploy_ecs/terraform/dagster-code-location). With two under one name the webserver heard the new server
  # and read the old one's code, and started runs from the old image until the next release. A queued run starts without
  # a code server (EcsRunLauncher); a sensor or schedule asks again.
  deployment_minimum_healthy_percent = 0
  deployment_maximum_percent         = 100
  # ECS refuses a maximum of 100 while it moves tasks between zones, which it turned on when it made this service.
  availability_zone_rebalancing = "DISABLED"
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
    subnets          = local.egress_subnets
    security_groups  = [data.aws_security_group.tasks.id]
    assign_public_ip = false
  }
  service_registries {
    registry_arn = aws_service_discovery_service.code_location[each.key].arn
  }
  wait_for_steady_state = true
  force_new_deployment  = true
  triggers = {
    database_password = local.database.password_versions.dagster_database
  }
  # A location's code reads the schema the release migrated (infra/aws-base, applied before this stack).
  depends_on = [aws_ecs_cluster_capacity_providers.platform]
  # A new capacity provider replaces the service (see aws_ecs_service.dagster).
  lifecycle {
    replace_triggered_by = [terraform_data.code_server_capacity[each.key]]
  }
}

# Each code location's capacity provider (contract ecs.service_capacity_reason).
resource "terraform_data" "code_server_capacity" {
  for_each = local.code_locations
  input    = each.value.capacity_provider
}

# After both services moved, the deploy asks the webserver which image's code it holds, and fails when it is another:
# the runs it starts take that image, and the old one's look like the new one's (2026-12-24).
resource "terraform_data" "code_server_read" {
  for_each         = local.code_locations
  triggers_replace = [aws_ecs_service.code_server[each.key].task_definition, aws_ecs_service.dagster["webserver"].task_definition]
  provisioner "local-exec" {
    interpreter = ["bash"]
    command     = "${path.module}/../aws-base/pre-deploy.sh"
    environment = merge(local.one_off_run_environment, {
      TASK_DEFINITION = "${aws_ecs_task_definition.check.family}:${aws_ecs_task_definition.check.revision}"
      SECURITY_GROUP  = aws_security_group.check.id
      OVERRIDES = jsonencode({ containerOverrides = [{
        name    = local.contract.checks.container
        command = ["release-read", jsonencode({ image = var.dagster_image })]
      }] })
    })
  }
  depends_on = [aws_ecs_service.code_server, aws_ecs_service.dagster]
}

output "code_servers" {
  value = { for name, service in aws_ecs_service.code_server : name => service.name }
}
