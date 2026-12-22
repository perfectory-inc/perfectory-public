# The domain-1 data API (contract data_api): one always-on task of four
# containers, after the identity service's shape (identity.tf):
#   init         the release's code-location image, `foundation-outbox-publisher init-search-serving` once: builds the
#                index on the empty engine, takes the DuckDB copy (registry, places, regions, roads) the index lane left
#                in the work store (contract data_api.copy_prefix) and leaves it and the search-only key on the shared
#                volume (config/search-index.contract.json serving_files). It fills the index by the
#                lane's own code (search_name_index_sync fill), so the index has one writer path and the copy one writer. Reads the catalog as the data API's own principal (select on
#                the tables its contracts name; infra/aws-lakekeeper identity.tf services).
#   meilisearch  the engine (engine_image, mirrored by digest); its data is rebuilt by the init at every start.
#   api          foundation-data-api on the loopback (api_port), once the init succeeded.
#   cloudflared  the tunnel infra/identity-edge makes (data-api-edge.tf), healthy only while connected.
# Dagster runs of the index lane reach the engine by Cloud Map at the lane's URL, the only inbound the task takes.
# It runs while its scaling's minimum is above 0 and Application Auto Scaling sets the count within the contract's bounds
# (autoscaling.tf); each task holds its own engine, so the lane restarts them all after a run that changed names.

locals {
  data_api              = local.contract.data_api
  data_api_service      = local.data_api.service
  data_api_running      = local.data_api_service.scaling.min_tasks > 0
  data_api_engine_image = "${local.contract.images.repository}@${local.versions.container_images[local.data_api.engine_image]}"
  # The shared volume: the code-location image makes the directory its user owns and declares it a VOLUME
  # (orchestration/deploy/Dockerfile.aws), so ECS copies that owner into the task's volume.
  data_api_serving = "/srv/data-api"
  # The engine's address is the index lane's (contract data_api.index_lane environment.URL): its Cloud Map name and port.
  data_api_address    = regex("^http://(?P<name>[a-z0-9-]+)\\.[^:/]+:(?P<port>[0-9]+)$", local.collect.lanes[local.data_api.index_lane].environment.URL)
  data_api_engine_url = "http://127.0.0.1:${local.data_api_address.port}"
  data_api_logs = {
    logDriver = "awslogs"
    options = {
      awslogs-group         = aws_cloudwatch_log_group.data_api.name
      awslogs-region        = local.contract.region
      awslogs-stream-prefix = local.data_api_service.log_prefix
    }
  }
  # The data API principal's catalog client (infra/aws-lakekeeper parameters.tf), injected by the execution role alone
  # under the names the publisher reads (lakehouse_catalog CatalogSettings; collect_lane.catalog_client gives a lane the same).
  data_api_catalog = merge(
    { for field, name in { client_id = "CLIENT_ID", client_secret = "CLIENT_SECRET" } : "FOUNDATION_PLATFORM_LAKEHOUSE_CATALOG_${name}" => "${local.lakekeeper_parameters}/principal/${local.data_api.catalog_principal}/${field}" },
    # The names a lane's run gets (orchestration/foundation_dagster/collect_lane.py catalog_client): the warehouse is
    # LAKEHOUSE_WAREHOUSE, not under CATALOG_ (2026-12-17: the first init refused to start without it).
    { for field, name in { token_uri = "CATALOG_CLIENT_TOKEN_URI", scope = "CATALOG_CLIENT_SCOPE", catalog_uri = "CATALOG_URI", warehouse = "WAREHOUSE" } : "FOUNDATION_PLATFORM_LAKEHOUSE_${name}" => "${local.lakekeeper_parameters}/catalog/${field}" },
  )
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
# the Dagster lane alone (the service gets the search-only key from the init). The engine's data is rebuilt at every
# start, so a new version only needs the task to start again.
ephemeral "aws_secretsmanager_random_password" "data_api_engine_key" {
  password_length     = 32
  exclude_punctuation = true
}

resource "aws_secretsmanager_secret_version" "data_api_engine_key" {
  secret_id                = aws_secretsmanager_secret.source[local.data_api.engine_key_source].id
  secret_string_wo         = ephemeral.aws_secretsmanager_random_password.data_api_engine_key.random_password
  secret_string_wo_version = 1
}

# Execution: pull, write its log, inject the engine key, the tunnel token and its catalog client. The task's own role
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

# The client secret is decrypted through SSM by the key's policy for this role alone (infra/aws-lakekeeper
# parameters.tf secret_readers), so no kms grant is here.
data "aws_iam_policy_document" "data_api_execution" {
  statement {
    sid       = "InjectItsSecrets"
    actions   = ["secretsmanager:GetSecretValue"]
    resources = [aws_secretsmanager_secret.source[local.data_api.engine_key_source].arn, data.aws_secretsmanager_secret.data_api_tunnel.arn]
  }
  statement {
    sid       = "InjectItsCatalogClient"
    actions   = ["ssm:GetParameters"]
    resources = values(local.data_api_catalog)
  }
}

resource "aws_iam_role_policy" "data_api_execution" {
  name   = "data-api-execution"
  role   = aws_iam_role.data_api_execution.id
  policy = data.aws_iam_policy_document.data_api_execution.json
}

# The engine's port from the platform's tasks (the Dagster lane's runs) alone; out, cloudflared's edge port (QUIC on
# UDP, HTTP/2 on TCP). The task is in the tasks' group too, which gives it HTTPS out and the catalog's port.
resource "aws_security_group" "data_api" {
  name        = local.data_api.task.security_group
  description = "Data API task: the search engine port from the platform tasks only"
  vpc_id      = aws_vpc.platform.id
}

resource "aws_vpc_security_group_ingress_rule" "data_api_engine" {
  security_group_id            = aws_security_group.data_api.id
  ip_protocol                  = "tcp"
  from_port                    = local.data_api_address.port
  to_port                      = local.data_api_address.port
  referenced_security_group_id = aws_security_group.tasks.id
}

resource "aws_vpc_security_group_egress_rule" "tasks_to_data_api_engine" {
  security_group_id            = aws_security_group.tasks.id
  ip_protocol                  = "tcp"
  from_port                    = local.data_api_address.port
  to_port                      = local.data_api_address.port
  referenced_security_group_id = aws_security_group.data_api.id
}

resource "aws_vpc_security_group_egress_rule" "data_api_tunnel" {
  for_each          = toset(["tcp", "udp"])
  security_group_id = aws_security_group.data_api.id
  ip_protocol       = each.key
  from_port         = local.tunnel_edge_port
  to_port           = local.tunnel_edge_port
  cidr_ipv4         = "0.0.0.0/0"
}

resource "aws_service_discovery_service" "data_api_engine" {
  name = local.data_api_address.name
  dns_config {
    namespace_id   = aws_service_discovery_private_dns_namespace.platform.id
    routing_policy = "MULTIVALUE"
    dns_records {
      type = "A"
      ttl  = 10
    }
  }
  # No health_check_custom_config, as the code locations' (code-servers.tf).
}

resource "aws_ecs_task_definition" "data_api" {
  family                   = local.data_api.task.family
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
      essential = true
      # No restart_policy: its index is in the container and `init` fills it once a task, so when it ends the task does.
      # Every interface: the Dagster lane's runs reach it by Cloud Map; its security group admits only them.
      environment = [
        { name = "MEILI_ENV", value = "production" },
        { name = "MEILI_HTTP_ADDR", value = "0.0.0.0:${local.data_api_address.port}" },
        { name = "MEILI_DB_PATH", value = "/meili_data/data.ms" },
        { name = "MEILI_NO_ANALYTICS", value = "true" },
      ]
      secrets = [{ name = "MEILI_MASTER_KEY", valueFrom = aws_secretsmanager_secret.source[local.data_api.engine_key_source].arn }]
      # GET /health is the one route the master key does not guard (Meilisearch docs, Master key); the image has curl.
      healthCheck      = { command = ["CMD", "curl", "-fsS", "${local.data_api_engine_url}/health"], interval = 10, timeout = 5, retries = 6, startPeriod = 20 }
      logConfiguration = local.data_api_logs
    },
    {
      name      = "init"
      image     = var.dagster_image
      essential = false
      command   = ["foundation-outbox-publisher", "init-search-serving"]
      # A blank setting is refused (settings::non_blank): index_sido empty, every 시도, leaves the name unset.
      environment = [for variable in [
        { name = "FOUNDATION_PLATFORM_LAKEHOUSE_CATALOG_PROVIDER", value = "iceberg_rest" },
        { name = "FOUNDATION_PLATFORM_SEARCH_INDEX_URL", value = local.data_api_engine_url },
        { name = "FOUNDATION_PLATFORM_SEARCH_INDEX_SERVING_DIR", value = local.data_api_serving },
        { name = "FOUNDATION_PLATFORM_SEARCH_INDEX_SIDO", value = local.data_api_service.index_sido },
        { name = "FOUNDATION_PLATFORM_SEARCH_INDEX_COPY_STORE", value = local.contract.collect.work_store.bucket },
        { name = "FOUNDATION_PLATFORM_SEARCH_INDEX_COPY_REGION", value = local.contract.region },
        { name = "FOUNDATION_PLATFORM_SEARCH_INDEX_COPY_PREFIX", value = local.data_api.copy_prefix },
      ] : variable if trimspace(variable.value) != ""]
      secrets = concat(
        [{ name = "FOUNDATION_PLATFORM_SEARCH_INDEX_API_KEY", valueFrom = aws_secretsmanager_secret.source[local.data_api.engine_key_source].arn }],
        [for name, parameter in local.data_api_catalog : { name = name, valueFrom = parameter }],
      )
      mountPoints      = [{ sourceVolume = "serving", containerPath = local.data_api_serving }]
      dependsOn        = [{ containerName = "meilisearch", condition = "HEALTHY" }]
      logConfiguration = local.data_api_logs
    },
    {
      name      = "api"
      image     = var.dagster_image
      essential = true
      command   = ["foundation-data-api"]
      # A blank setting is refused, as the init's: no SIDO is every 시도.
      environment = [for variable in [
        { name = "FOUNDATION_PLATFORM_DATA_API_LISTEN", value = "127.0.0.1:${local.data_api_service.api_port}" },
        { name = "FOUNDATION_PLATFORM_DATA_API_SEARCH_URL", value = local.data_api_engine_url },
        { name = "FOUNDATION_PLATFORM_DATA_API_SERVING_DIR", value = local.data_api_serving },
        { name = "FOUNDATION_PLATFORM_DATA_API_SIDO", value = local.data_api_service.index_sido },
        { name = "FOUNDATION_PLATFORM_DATA_API_COPY_STORE", value = local.contract.collect.work_store.bucket },
        { name = "FOUNDATION_PLATFORM_DATA_API_COPY_REGION", value = local.contract.region },
        { name = "FOUNDATION_PLATFORM_DATA_API_COPY_PREFIX", value = local.data_api.copy_prefix },
      ] : variable if trimspace(variable.value) != ""]
      # It takes the index lane's newer copies beside the first while it runs (copy.rs).
      mountPoints = [{ sourceVolume = "serving", containerPath = local.data_api_serving }]
      dependsOn   = [{ containerName = "init", condition = "SUCCESS" }]
      # The image has Python and no curl. The path the edge probe asks too (contract data_api.health): it reads the
      # registry copy, so a deployment whose task cannot answer places and regions never turns healthy and rolls back
      # (2026-12-22: asked the filter attributes, which read no copy, one without a copy passed).
      healthCheck      = merge(local.health_check, { command = ["CMD", "python", "-c", "import urllib.request; urllib.request.urlopen('http://127.0.0.1:${local.data_api_service.api_port}${local.data_api.health.path}', timeout=4)"], startPeriod = 15 })
      restartPolicy    = local.restart_policy
      logConfiguration = local.data_api_logs
    },
    {
      name        = "cloudflared"
      image       = local.identity_images.cloudflared
      essential   = true
      command     = ["tunnel", "--no-autoupdate", "run"]
      environment = local.tunnel_environment
      secrets     = [{ name = "TUNNEL_TOKEN", valueFrom = data.aws_secretsmanager_secret.data_api_tunnel.arn }]
      dependsOn   = [{ containerName = "api", condition = "HEALTHY" }]
      # Healthy only while the tunnel holds a connection to the edge, as the identity task's (identity.tf).
      healthCheck      = merge(local.health_check, { command = ["CMD", "/usr/local/bin/cloudflared", "tunnel", "--metrics", local.tunnel_metrics, "ready"], startPeriod = 30 })
      restartPolicy    = local.restart_policy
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

# The task's own role: the init and the service read the copies (contract data_api.copy_prefix) in the work store,
# nothing else.
resource "aws_iam_role" "data_api" {
  name                 = local.contract.data_api.task.role
  assume_role_policy   = data.aws_iam_policy_document.ecs_tasks_assume.json
  permissions_boundary = local.workload_boundary
}

data "aws_iam_policy_document" "data_api" {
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
    sid       = "ReadTheCopies"
    actions   = ["s3:GetObject"]
    resources = ["${local.work_bucket}/${local.data_api.copy_prefix}*"]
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
  # deployment, and the init takes a copy and rebuilds its own engine, so the two tasks never share a write.
  deployment_minimum_healthy_percent = 100
  deployment_maximum_percent         = 200
  deployment_circuit_breaker {
    enable   = local.deployment_circuit_breaker.enable
    rollback = local.deployment_circuit_breaker.rollback
  }
  # The NAT's zone, as the one-off tasks (network.egress): no traffic crosses zones.
  network_configuration {
    subnets          = local.egress_subnets
    security_groups  = [aws_security_group.tasks.id, aws_security_group.data_api.id]
    assign_public_ip = false
  }
  service_registries {
    registry_arn = aws_service_discovery_service.data_api_engine.arn
  }
  wait_for_steady_state = true
  depends_on            = [aws_iam_role_policy.data_api_execution, aws_secretsmanager_secret_version.data_api_engine_key]
  # Only while it is to run, as identity's; then Application Auto Scaling owns the count (autoscaling.tf).
  lifecycle {
    enabled        = local.data_api_running
    ignore_changes = [desired_count]
  }
}
