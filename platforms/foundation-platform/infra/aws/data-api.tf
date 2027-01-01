# The domain-1 data API (contract data_api): tasks of four containers, after the identity service's shape (identity.tf):
#   init         `foundation-data-api init` once, from the service's own image (service-images.tf): takes the engine's
#                snapshot of the names and the deals' files the lanes left in the work store (contract
#                data_api.copy_prefix) and leaves them and the search-only key on the shared volume
#                (config/search-index.contract.json serving_files). It writes no index and reads no catalog.
#   meilisearch  the engine (engine_image, mirrored by digest), started from that snapshot. The search alone needs it: it
#                may end and start again while the task answers everything else.
#   api          foundation-data-api on api_port, once the init succeeded: it reads the edition in service from the work
#                store (crate foundation-serving-files).
#   cloudflared  the tunnel infra/identity-edge makes (data-api-edge.tf), healthy only while connected. It waits for the
#                service and the engine, so a task takes no question before it answers every kind.
# The tunnel is the public's one way in; the services that call it reach the port (internal-apis.tf). The index
# lane fills an engine of its own.
# It runs while its scaling's minimum is above 0 and Application Auto Scaling sets the count within the contract's bounds
# (autoscaling.tf); each task holds its own engine, so the lane restarts them all after a run that changed names.

locals {
  data_api              = local.contract.data_api
  data_api_service      = local.data_api.service
  data_api_running      = local.data_api_service.scaling.min_tasks > 0
  data_api_engine_image = "${local.image_mirrors}@${local.versions.container_images[local.data_api.engine_image]}"
  # The shared volume: the service's image makes the directory its user owns and declares it a VOLUME
  # (orchestration/deploy/Dockerfile.aws-services), so ECS copies that owner into the task's volume.
  data_api_serving = "/srv/data-api"
  # The snapshot the init leaves and the engine starts from.
  data_api_snapshot   = "${local.data_api_serving}/names.snapshot"
  data_api_engine_url = "http://127.0.0.1:${local.data_api_service.engine_port}"
  # How ECS looks at each container: what waits for one waits for its next look, and five seconds is the least ECS takes.
  # Ten looks give a busy one the minute the other services' four give (main.tf health_check).
  data_api_look = { interval = 5, timeout = 5, retries = 10 }
  # The service's settings, which its init reads too. A blank one is refused (settings::non_blank): index_sido empty,
  # every 시도, leaves the name unset.
  data_api_settings = [for variable in [
    { name = "FOUNDATION_PLATFORM_DATA_API_LISTEN", value = "0.0.0.0:${local.data_api_service.api_port}" },
    { name = "FOUNDATION_PLATFORM_DATA_API_SEARCH_URL", value = local.data_api_engine_url },
    { name = "FOUNDATION_PLATFORM_DATA_API_SERVING_DIR", value = local.data_api_serving },
    { name = "FOUNDATION_PLATFORM_DATA_API_SIDO", value = local.data_api_service.index_sido },
    { name = "FOUNDATION_PLATFORM_DATA_API_COPY_STORE", value = local.contract.collect.work_store.bucket },
    { name = "FOUNDATION_PLATFORM_DATA_API_COPY_REGION", value = local.contract.region },
    { name = "FOUNDATION_PLATFORM_DATA_API_COPY_PREFIX", value = local.data_api.copy_prefix },
    { name = "FOUNDATION_PLATFORM_DATA_API_RELEASE", value = var.service_images["data-api"] },
  ] : variable if trimspace(variable.value) != ""]
  data_api_logs = {
    logDriver = "awslogs"
    options = {
      awslogs-group         = aws_cloudwatch_log_group.data_api.name
      awslogs-region        = local.contract.region
      awslogs-stream-prefix = local.data_api_service.log_prefix
    }
  }
}

# The tunnel's secret, which infra/identity-edge makes (data-api-edge.tf): ECS injects a Secrets Manager secret by its
# ARN only (a bare name is read as an SSM parameter; 2026-12-17 the first task failed so), as identity.tf's.
data "aws_secretsmanager_secret" "data_api_tunnel" {
  name = local.data_api.tunnel_secret
}

resource "aws_cloudwatch_log_group" "data_api" {
  name              = local.data_api.task.log_group
  retention_in_days = local.contract.logs.retention_days
}

# The engine's master key, in its source slot (contract data_api.engine_key_source; collect.tf): held by the init and
# the Dagster lane alone (the service gets the search-only key from the init). The snapshot carries the search-only key's
# uid and each engine works the key out under the master key it starts with, so a new version only needs the task to
# start again.
ephemeral "aws_secretsmanager_random_password" "data_api_engine_key" {
  password_length     = 32
  exclude_punctuation = true
}

resource "aws_secretsmanager_secret_version" "data_api_engine_key" {
  secret_id                = aws_secretsmanager_secret.source[local.data_api.engine_key_source].id
  secret_string_wo         = ephemeral.aws_secretsmanager_random_password.data_api_engine_key.random_password
  secret_string_wo_version = 1
}

# Execution: pull, write its log, inject the engine key and the tunnel token. The task's own role
# (below) reads the copy alone.
resource "aws_iam_role" "data_api_execution" {
  name                 = local.contract.data_api.task.execution_role
  assume_role_policy   = data.aws_iam_policy_document.ecs_tasks_assume.json
  permissions_boundary = local.workload_boundary
}

resource "aws_iam_role_policy_attachment" "data_api_execution" {
  role       = aws_iam_role.data_api_execution.name
  policy_arn = "arn:aws:iam::aws:policy/service-role/AmazonECSTaskExecutionRolePolicy"
}

data "aws_iam_policy_document" "data_api_execution" {
  statement {
    sid       = "InjectItsSecrets"
    actions   = ["secretsmanager:GetSecretValue"]
    resources = [aws_secretsmanager_secret.source[local.data_api.engine_key_source].arn, data.aws_secretsmanager_secret.data_api_tunnel.arn]
  }
}

resource "aws_iam_role_policy" "data_api_execution" {
  name   = "data-api-execution"
  role   = aws_iam_role.data_api_execution.id
  policy = data.aws_iam_policy_document.data_api_execution.json
}

# In, the internal callers' alone (internal-apis.tf); out, cloudflared's edge port (QUIC on UDP, HTTP/2 on TCP). The task is in the tasks' group too, which gives it HTTPS out and the catalog's port.
resource "aws_security_group" "data_api" {
  name        = local.data_api.task.security_group
  description = "Data API task: the search engine port from the platform tasks only"
  vpc_id      = data.aws_vpc.platform.id
}

resource "aws_vpc_security_group_egress_rule" "data_api_tunnel" {
  for_each          = toset(["tcp", "udp"])
  security_group_id = aws_security_group.data_api.id
  ip_protocol       = each.key
  from_port         = local.tunnel_edge_port
  to_port           = local.tunnel_edge_port
  cidr_ipv4         = "0.0.0.0/0"
}

resource "aws_ecs_task_definition" "data_api" {
  family                   = local.data_api.task.family
  skip_destroy             = true # scripts/deploy/service_back.py runs it again
  requires_compatibilities = ["FARGATE"]
  network_mode             = "awsvpc"
  cpu                      = local.data_api_service.size.cpu
  memory                   = local.data_api_service.size.memory
  execution_role_arn       = aws_iam_role.data_api_execution.arn
  task_role_arn            = aws_iam_role.data_api.arn
  runtime_platform {
    cpu_architecture        = "ARM64"
    operating_system_family = "LINUX"
  }
  volume {
    name = "serving"
  }
  container_definitions = jsonencode([
    {
      name      = "meilisearch"
      image     = local.data_api_engine_image
      essential = false
      # One that ends is started again in the running task (a minute is the least ECS takes), on the database it opened.
      restartPolicy = { enabled = true, restartAttemptPeriod = 60 }
      environment = [
        { name = "MEILI_ENV", value = "production" },
        { name = "MEILI_HTTP_ADDR", value = "127.0.0.1:${local.data_api_service.engine_port}" },
        { name = "MEILI_DB_PATH", value = "/meili_data/data.ms" },
        { name = "MEILI_IMPORT_SNAPSHOT", value = local.data_api_snapshot },
        { name = "MEILI_IGNORE_SNAPSHOT_IF_DB_EXISTS", value = "true" },
        { name = "MEILI_NO_ANALYTICS", value = "true" },
      ]
      secrets = [{ name = "MEILI_MASTER_KEY", valueFrom = aws_secretsmanager_secret.source[local.data_api.engine_key_source].arn }]
      # GET /health is the one route the master key does not guard (Meilisearch docs, Master key); the image has curl.
      mountPoints      = [{ sourceVolume = "serving", containerPath = local.data_api_serving, readOnly = true }]
      dependsOn        = [{ containerName = "init", condition = "SUCCESS" }]
      healthCheck      = merge(local.data_api_look, { command = ["CMD", "curl", "-fsS", "${local.data_api_engine_url}/health"], startPeriod = 20 })
      logConfiguration = local.data_api_logs
    },
    {
      name      = "init"
      image     = var.service_images["data-api"]
      essential = false
      command   = ["foundation-data-api", "init"]
      environment = concat(local.data_api_settings, [
        { name = "FOUNDATION_PLATFORM_SEARCH_INDEX_ENGINE_IMAGE", value = local.data_api.engine_image },
        { name = "FOUNDATION_PLATFORM_SEARCH_INDEX_IMPORT_SNAPSHOT", value = local.data_api_snapshot },
      ])
      secrets          = [{ name = "FOUNDATION_PLATFORM_SEARCH_INDEX_API_KEY", valueFrom = aws_secretsmanager_secret.source[local.data_api.engine_key_source].arn }]
      mountPoints      = [{ sourceVolume = "serving", containerPath = local.data_api_serving }]
      logConfiguration = local.data_api_logs
    },
    {
      name        = "api"
      image       = var.service_images["data-api"]
      essential   = true
      command     = ["foundation-data-api"]
      environment = local.data_api_settings
      # It takes the lanes' newer deals beside the first while it runs (copy.rs).
      mountPoints = [{ sourceVolume = "serving", containerPath = local.data_api_serving }]
      dependsOn   = [{ containerName = "init", condition = "SUCCESS" }]
      # The path the edge probe asks too (contract data_api.health): it answers from the edition in service, so a
      # deployment whose task cannot open one never turns healthy and rolls back.
      healthCheck      = merge(local.data_api_look, { command = ["CMD", "bash", "-c", format(local.http_health, local.data_api_service.api_port, local.data_api.health.path)], startPeriod = 15 })
      logConfiguration = local.data_api_logs
    },
    {
      name        = "cloudflared"
      image       = local.identity_images.cloudflared
      essential   = true
      command     = ["tunnel", "--no-autoupdate", "run"]
      environment = local.tunnel_environment
      secrets     = [{ name = "TUNNEL_TOKEN", valueFrom = data.aws_secretsmanager_secret.data_api_tunnel.arn }]
      dependsOn   = [{ containerName = "api", condition = "HEALTHY" }, { containerName = "meilisearch", condition = "HEALTHY" }]
      # Healthy only while the tunnel holds a connection to the edge, as the identity task's (identity.tf).
      healthCheck      = merge(local.data_api_look, { command = ["CMD", "/usr/local/bin/cloudflared", "tunnel", "--metrics", local.tunnel_metrics, "ready"], startPeriod = 30 })
      logConfiguration = local.data_api_logs
    },
  ])
}

# The task's copy (contract data_api.copy_prefix): the index lane's run role writes it, under the copy prefix of the work
# store (work.tf) alone, and deletes the one its record no longer names; a run that changed the names starts this
# service's new deployment (contract collect lane redeploys), and nothing else of ECS.
resource "aws_iam_role_policy" "data_api_copy_writer" {
  name   = "data-api-copy"
  role   = aws_iam_role.lane[local.data_api.index_lane].id
  policy = data.aws_iam_policy_document.data_api_copy_writer.json
}

data "aws_iam_policy_document" "data_api_copy_writer" {
  statement {
    sid       = "ListTheCopies"
    actions   = ["s3:ListBucket"]
    resources = [local.work_bucket]
    condition {
      test     = "StringLike"
      variable = "s3:prefix"
      values   = ["${local.data_api.copy_prefix}*"]
    }
  }
  statement {
    sid       = "WriteTheCopies"
    actions   = ["s3:AbortMultipartUpload", "s3:DeleteObject", "s3:GetObject", "s3:PutObject"]
    resources = ["${local.work_bucket}/${local.data_api.copy_prefix}*"]
  }
  statement {
    sid       = "RedeployTheService"
    actions   = ["ecs:UpdateService"]
    resources = ["arn:aws:ecs:${local.contract.region}:${local.contract.account.id}:service/${aws_ecs_cluster.platform.name}/${local.data_api_service.name}"]
  }
}

# The nation's files beside the copy (contract data_api.file_lanes): each lane writes its one kind of file of the scope
# all, and no other copy.
resource "aws_iam_role_policy" "data_api_file_writer" {
  for_each = local.data_api.file_lanes
  name     = "data-api-${each.key}"
  role     = aws_iam_role.lane[each.value].id
  policy   = data.aws_iam_policy_document.data_api_file_writer[each.key].json
}

data "aws_iam_policy_document" "data_api_file_writer" {
  for_each = local.data_api.file_lanes
  statement {
    sid       = "ListTheFile"
    actions   = ["s3:ListBucket"]
    resources = [local.work_bucket]
    condition {
      test     = "StringLike"
      variable = "s3:prefix"
      values   = ["${local.data_api.copy_prefix}all/${each.key}*"]
    }
  }
  statement {
    sid       = "WriteTheFile"
    actions   = ["s3:AbortMultipartUpload", "s3:DeleteObject", "s3:GetObject", "s3:PutObject"]
    resources = ["${local.work_bucket}/${local.data_api.copy_prefix}all/${each.key}*"]
  }
}

# The lane that switches the edition (contract collect.serving_edition_lane) looks whether each of those lanes left its files of
# the next one: their records alone. A record that is not there reads as absent, not refused, only with the list.
resource "aws_iam_role_policy" "data_api_edition_reader" {
  name   = "data-api-edition"
  role   = aws_iam_role.lane[local.collect.serving_edition_lane].id
  policy = data.aws_iam_policy_document.data_api_edition_reader.json
}

data "aws_iam_policy_document" "data_api_edition_reader" {
  statement {
    sid       = "ListTheRecords"
    actions   = ["s3:ListBucket"]
    resources = [local.work_bucket]
    condition {
      test     = "StringLike"
      variable = "s3:prefix"
      values   = ["${local.data_api.copy_prefix}all/*"]
    }
  }
  statement {
    sid       = "ReadTheRecords"
    actions   = ["s3:GetObject"]
    resources = ["${local.work_bucket}/${local.data_api.copy_prefix}all/*.json"]
  }
}

# The task's own role: the init and the service read the serving files (crate foundation-serving-files; the deals and the
# names' snapshot under the contract's data_api.copy_prefix among them) in the work store, nothing else. One that is not
# there reads as absent, not refused, only with the list.
resource "aws_iam_role" "data_api" {
  name                 = local.contract.data_api.task.role
  assume_role_policy   = data.aws_iam_policy_document.ecs_tasks_assume.json
  permissions_boundary = local.workload_boundary
}

data "aws_iam_policy_document" "data_api" {
  statement {
    sid       = "ListTheServingFiles"
    actions   = ["s3:ListBucket"]
    resources = [local.work_bucket]
    condition {
      test     = "StringLike"
      variable = "s3:prefix"
      values   = ["serving/*"]
    }
  }
  statement {
    sid       = "ReadTheServingFiles"
    actions   = ["s3:GetObject"]
    resources = ["${local.work_bucket}/serving/*"]
  }
}

resource "aws_iam_role_policy" "data_api" {
  name   = "data-api"
  role   = aws_iam_role.data_api.id
  policy = data.aws_iam_policy_document.data_api.json
}

resource "aws_ecs_service" "data_api" {
  name             = local.data_api_service.name
  cluster          = aws_ecs_cluster.platform.id
  task_definition  = aws_ecs_task_definition.data_api.arn
  desired_count    = local.data_api_service.scaling.min_tasks
  launch_type      = "FARGATE"
  platform_version = "LATEST"
  propagate_tags   = "SERVICE"
  # The old task answers until the new one is healthy (coordinator 2026-12-21): changed names start a new
  # deployment, and each task's engine is its own, started from the snapshot, so the two never share a write.
  deployment_minimum_healthy_percent = 100
  deployment_maximum_percent         = 200
  deployment_circuit_breaker {
    enable   = local.deployment_circuit_breaker.enable
    rollback = local.deployment_circuit_breaker.rollback
  }
  network_configuration {
    # Two zones from two tasks, as identity: a zone that fails leaves the answers the other. The tunnel goes out over IPv6
    # and the files come through the bucket's gateway endpoint, so neither needs the NAT's zone.
    subnets          = local.data_api_service.scaling.min_tasks > 1 ? [for subnet in data.aws_subnet.private : subnet.id] : local.egress_subnets
    security_groups  = [data.aws_security_group.tasks.id, aws_security_group.data_api.id]
    assign_public_ip = false
  }
  # The internal callers' private name for it (internal-apis.tf).
  service_registries {
    registry_arn = aws_service_discovery_service.internal["data_api"].arn
  }
  wait_for_steady_state = true
  depends_on            = [aws_iam_role_policy.data_api_execution, aws_secretsmanager_secret_version.data_api_engine_key]
  # Only while it is to run, as identity's; then Application Auto Scaling owns the count (autoscaling.tf).
  lifecycle {
    enabled        = local.data_api_running
    ignore_changes = [desired_count]
  }
}
