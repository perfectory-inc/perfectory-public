# The domain-2 listing API (root ADR-0658 §9 slice 6; contract listing_api): one always-on task of two containers, after
# the data API's shape (data-api.tf):
#   api          foundation-listing-api on the loopback (api_port), from the release's code-location image, which carries
#                its DuckDB build and extensions. One listing it reads from the store as its own database role; the list
#                from its copy of silver.listing_version, read as its own catalog principal (select on the tables its
#                contract names; infra/aws-lakekeeper identity.tf services).
#   cloudflared  the tunnel infra/identity-edge makes, healthy only while connected.
# Nothing comes in to the task: the tunnel is its one way in.

locals {
  listing_api         = local.contract.listing_api
  listing_api_service = local.listing_api.service
  listing_api_logs = {
    logDriver = "awslogs"
    options = {
      awslogs-group         = aws_cloudwatch_log_group.listing_api.name
      awslogs-region        = local.contract.region
      awslogs-stream-prefix = local.listing_api_service.log_prefix
    }
  }
  # The listing API principal's catalog client (infra/aws-lakekeeper parameters.tf), under the names the publisher's
  # catalog settings read, as the data API's (data-api.tf data_api_catalog).
  listing_api_catalog = merge(
    { for field, name in { client_id = "CLIENT_ID", client_secret = "CLIENT_SECRET" } : "FOUNDATION_PLATFORM_LAKEHOUSE_CATALOG_${name}" => "${local.lakekeeper_parameters}/principal/${local.listing_api.catalog_principal}/${field}" },
    { for field, name in { token_uri = "CATALOG_CLIENT_TOKEN_URI", scope = "CATALOG_CLIENT_SCOPE", catalog_uri = "CATALOG_URI", warehouse = "WAREHOUSE" } : "FOUNDATION_PLATFORM_LAKEHOUSE_${name}" => "${local.lakekeeper_parameters}/catalog/${field}" },
  )
}

# The tunnel's secret, which infra/identity-edge makes, by name (as identity_smtp_secret): this stack never reads it, so
# its plan does not wait on that stack's apply (aws-apply 2026-12-17: the plan role met the name before the secret).
locals {
  listing_api_tunnel_secret = "arn:aws:secretsmanager:${local.contract.region}:${local.contract.account.id}:secret:${local.listing_api.tunnel_secret}"
}

resource "aws_cloudwatch_log_group" "listing_api" {
  name              = local.listing_api.task.log_group
  retention_in_days = 30
}

# Execution: pull, write its log, inject its database password, the tunnel token and its catalog client. The task has no
# role of its own: neither container calls AWS.
resource "aws_iam_role" "listing_api_execution" {
  name                 = local.contract.listing_api.task.execution_role
  assume_role_policy   = data.aws_iam_policy_document.ecs_tasks_assume.json
  permissions_boundary = local.workload_boundary
}

resource "aws_iam_role_policy_attachment" "listing_api_execution" {
  role       = aws_iam_role.listing_api_execution.name
  policy_arn = "arn:aws:iam::aws:policy/service-role/AmazonECSTaskExecutionRolePolicy"
}

data "aws_iam_policy_document" "listing_api_execution" {
  statement {
    sid       = "InjectItsSecrets"
    actions   = ["secretsmanager:GetSecretValue"]
    # The tunnel's secret as the task names it (its ARN without the random suffix) and as its full ARN: ECS asked for
    # the first and was refused while only the second was allowed (prod-check aws-describe 2026-12-17: AccessDenied).
    resources = [aws_secretsmanager_secret.foundation_listing.arn, local.listing_api_tunnel_secret, "${local.listing_api_tunnel_secret}-*"]
  }
  statement {
    sid       = "InjectItsCatalogClient"
    actions   = ["ssm:GetParameters"]
    resources = values(local.listing_api_catalog)
  }
}

resource "aws_iam_role_policy" "listing_api_execution" {
  name   = "listing-api-execution"
  role   = aws_iam_role.listing_api_execution.id
  policy = data.aws_iam_policy_document.listing_api_execution.json
}

# No way in; out, cloudflared's edge port (QUIC on UDP, HTTP/2 on TCP). The tasks' group gives it HTTPS out, the
# catalog's port and the database's.
resource "aws_security_group" "listing_api" {
  name        = local.listing_api.task.security_group
  description = "Listing API task: the tunnel out, nothing in"
  vpc_id      = aws_vpc.platform.id
}

resource "aws_vpc_security_group_egress_rule" "listing_api_tunnel" {
  for_each          = toset(["tcp", "udp"])
  security_group_id = aws_security_group.listing_api.id
  ip_protocol       = each.key
  from_port         = 7844
  to_port           = 7844
  cidr_ipv4         = "0.0.0.0/0"
}

resource "aws_ecs_task_definition" "listing_api" {
  family                   = local.listing_api.task.family
  requires_compatibilities = ["FARGATE"]
  network_mode             = "awsvpc"
  cpu                      = local.listing_api_service.size.cpu
  memory                   = local.listing_api_service.size.memory
  execution_role_arn       = aws_iam_role.listing_api_execution.arn
  runtime_platform {
    cpu_architecture        = "ARM64"
    operating_system_family = "LINUX"
  }
  container_definitions = jsonencode([
    {
      name      = "api"
      image     = var.dagster_image
      essential = true
      command   = ["/opt/foundation-platform/release/foundation-listing-api"]
      # The password reaches sqlx as PGPASSWORD (the URL names none), as the staff task's (staff.tf).
      environment = [
        { name = "FOUNDATION_PLATFORM_LISTING_API_LISTEN", value = "127.0.0.1:${local.listing_api_service.api_port}" },
        { name = "FOUNDATION_PLATFORM_LISTING_API_DATABASE_URL", value = "postgres://${local.foundation.listing_username}@${aws_db_instance.platform.address}:${aws_db_instance.platform.port}/${local.foundation.name}?sslmode=require&application_name=foundation-listing-api" },
        { name = "FOUNDATION_PLATFORM_LAKEHOUSE_CATALOG_PROVIDER", value = "iceberg_rest" },
      ]
      secrets = concat(
        [{ name = "PGPASSWORD", valueFrom = "${aws_secretsmanager_secret.foundation_listing.arn}:password::" }],
        [for name, parameter in local.listing_api_catalog : { name = name, valueFrom = parameter }],
      )
      # The image has Python and no curl: the health route, which reads nothing.
      healthCheck      = { command = ["CMD", "python", "-c", "import urllib.request; urllib.request.urlopen('http://127.0.0.1:${local.listing_api_service.api_port}/healthz', timeout=4)"], interval = 15, timeout = 5, retries = 4, startPeriod = 15 }
      logConfiguration = local.listing_api_logs
    },
    {
      name        = "cloudflared"
      image       = local.identity_images.cloudflared
      essential   = true
      command     = ["tunnel", "--no-autoupdate", "run"]
      environment = [{ name = "TUNNEL_METRICS", value = local.identity_tunnel_metrics }]
      secrets     = [{ name = "TUNNEL_TOKEN", valueFrom = local.listing_api_tunnel_secret }]
      dependsOn   = [{ containerName = "api", condition = "HEALTHY" }]
      # Healthy only while the tunnel holds a connection to the edge, as the identity task's (identity.tf).
      healthCheck      = { command = ["CMD", "/usr/local/bin/cloudflared", "tunnel", "--metrics", local.identity_tunnel_metrics, "ready"], interval = 15, timeout = 5, retries = 4, startPeriod = 30 }
      logConfiguration = local.listing_api_logs
    },
  ])
}

resource "aws_ecs_service" "listing_api" {
  name             = local.listing_api_service.name
  cluster          = aws_ecs_cluster.platform.id
  task_definition  = aws_ecs_task_definition.listing_api.arn
  desired_count    = local.listing_api_service.desired_count
  launch_type      = "FARGATE"
  platform_version = "LATEST"
  propagate_tags   = "SERVICE"
  # One task; a new one may start beside the old, since the store and the lakehouse are its only state.
  deployment_minimum_healthy_percent = 100
  deployment_maximum_percent         = 200
  deployment_circuit_breaker {
    enable   = true
    rollback = true
  }
  # The NAT's zone, as the one-off tasks (network.egress): no traffic crosses zones.
  network_configuration {
    subnets          = local.egress_subnets
    security_groups  = [aws_security_group.tasks.id, aws_security_group.listing_api.id]
    assign_public_ip = false
  }
  wait_for_steady_state = true
  depends_on            = [aws_iam_role_policy.listing_api_execution, terraform_data.database_bootstrap]
}
