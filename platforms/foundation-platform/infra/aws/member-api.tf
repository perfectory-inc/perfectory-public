# The domain-3 member API (root ADR-0664 §9 slice 2; contract member_api): one always-on task of two containers, after
# the listing API's shape (listing-api.tf):
#   api          foundation-member-api on the loopback (api_port), from the release's code-location image. It reads the
#                store as its own database role, the only role on the schema member, and verifies a member's token with
#                the public issuer's published keys for the platform project (its audience, identity.secrets.results).
#   cloudflared  the tunnel infra/identity-edge makes, healthy only while connected.
# Nothing comes in to the task: the tunnel is its one way in. It reads no lakehouse table, so it has no catalog client.

locals {
  member_api         = local.contract.member_api
  member_api_service = local.member_api.service
  member_api_logs = {
    logDriver = "awslogs"
    options = {
      awslogs-group         = aws_cloudwatch_log_group.member_api.name
      awslogs-region        = local.contract.region
      awslogs-stream-prefix = local.member_api_service.log_prefix
    }
  }
}

# The tunnel's secret, which infra/identity-edge makes, by its full ARN, as the listing task names its (listing-api.tf).
data "aws_secretsmanager_secret" "member_api_tunnel" {
  name = local.member_api.tunnel_secret
}

resource "aws_cloudwatch_log_group" "member_api" {
  name              = local.member_api.task.log_group
  retention_in_days = local.contract.ecs.log_retention_days
}

# Execution: pull, write its log, inject its database password, the tunnel token and the platform project's id (the
# audience; from the identity results, as the staff task's, staff.tf). The task has no role of its own: neither container
# calls AWS.
resource "aws_iam_role" "member_api_execution" {
  name                 = local.contract.member_api.task.execution_role
  assume_role_policy   = data.aws_iam_policy_document.ecs_tasks_assume.json
  permissions_boundary = local.workload_boundary
}

resource "aws_iam_role_policy_attachment" "member_api_execution" {
  role       = aws_iam_role.member_api_execution.name
  policy_arn = "arn:aws:iam::aws:policy/service-role/AmazonECSTaskExecutionRolePolicy"
}

data "aws_iam_policy_document" "member_api_execution" {
  statement {
    sid     = "InjectItsSecrets"
    actions = ["secretsmanager:GetSecretValue"]
    resources = [aws_secretsmanager_secret.foundation_member.arn, data.aws_secretsmanager_secret.member_api_tunnel.arn,
    aws_secretsmanager_secret.identity_results.arn]
  }
}

resource "aws_iam_role_policy" "member_api_execution" {
  name   = "member-api-execution"
  role   = aws_iam_role.member_api_execution.id
  policy = data.aws_iam_policy_document.member_api_execution.json
}

# No way in; out, cloudflared's edge port (QUIC on UDP, HTTP/2 on TCP). The tasks' group gives it HTTPS out (the
# issuer's keys) and the database's port.
resource "aws_security_group" "member_api" {
  name        = local.member_api.task.security_group
  description = "Member API task: the tunnel out, nothing in"
  vpc_id      = aws_vpc.platform.id
}

resource "aws_vpc_security_group_egress_rule" "member_api_tunnel" {
  for_each          = toset(["tcp", "udp"])
  security_group_id = aws_security_group.member_api.id
  ip_protocol       = each.key
  from_port         = local.tunnel_edge_port
  to_port           = local.tunnel_edge_port
  cidr_ipv4         = "0.0.0.0/0"
}

resource "aws_ecs_task_definition" "member_api" {
  family                   = local.member_api.task.family
  requires_compatibilities = ["FARGATE"]
  network_mode             = "awsvpc"
  cpu                      = local.member_api_service.size.cpu
  memory                   = local.member_api_service.size.memory
  execution_role_arn       = aws_iam_role.member_api_execution.arn
  runtime_platform {
    cpu_architecture        = "ARM64"
    operating_system_family = "LINUX"
  }
  container_definitions = jsonencode([
    {
      name      = "api"
      image     = var.dagster_image
      essential = true
      command   = ["/opt/foundation-platform/release/foundation-member-api"]
      # The password reaches sqlx as PGPASSWORD (the URL names none), as the listing task's (listing-api.tf).
      environment = [
        { name = "FOUNDATION_PLATFORM_MEMBER_API_LISTEN", value = "127.0.0.1:${local.member_api_service.api_port}" },
        { name = "FOUNDATION_PLATFORM_MEMBER_API_DATABASE_URL", value = "postgres://${local.foundation.member_username}@${aws_db_instance.platform.address}:${aws_db_instance.platform.port}/${local.foundation.name}?sslmode=require&application_name=foundation-member-api" },
        { name = "FOUNDATION_PLATFORM_MEMBER_API_OIDC_ISSUER", value = "${local.identity_issuer.scheme}://${local.identity_issuer.host}" },
      ]
      secrets = [
        { name = "PGPASSWORD", valueFrom = "${aws_secretsmanager_secret.foundation_member.arn}:password::" },
        { name = "FOUNDATION_PLATFORM_MEMBER_API_OIDC_AUDIENCE", valueFrom = "${aws_secretsmanager_secret.identity_results.arn}:project_id::" },
      ]
      # The image has Python and no curl: the health route, which reads nothing.
      healthCheck      = merge(local.health_check, { command = ["CMD", "python", "-c", "import urllib.request; urllib.request.urlopen('http://127.0.0.1:${local.member_api_service.api_port}/healthz', timeout=4)"], startPeriod = 15 })
      logConfiguration = local.member_api_logs
    },
    {
      name        = "cloudflared"
      image       = local.identity_images.cloudflared
      essential   = true
      command     = ["tunnel", "--no-autoupdate", "run"]
      environment = [{ name = "TUNNEL_METRICS", value = local.tunnel_metrics }]
      secrets     = [{ name = "TUNNEL_TOKEN", valueFrom = data.aws_secretsmanager_secret.member_api_tunnel.arn }]
      dependsOn   = [{ containerName = "api", condition = "HEALTHY" }]
      # Healthy only while the tunnel holds a connection to the edge, as the listing task's (listing-api.tf).
      healthCheck      = merge(local.health_check, { command = ["CMD", "/usr/local/bin/cloudflared", "tunnel", "--metrics", local.tunnel_metrics, "ready"], startPeriod = 30 })
      logConfiguration = local.member_api_logs
    },
  ])
}

resource "aws_ecs_service" "member_api" {
  name             = local.member_api_service.name
  cluster          = aws_ecs_cluster.platform.id
  task_definition  = aws_ecs_task_definition.member_api.arn
  desired_count    = local.member_api_service.desired_count
  launch_type      = "FARGATE"
  platform_version = "LATEST"
  propagate_tags   = "SERVICE"
  # One task; a new one may start beside the old, since the store is its only state.
  deployment_minimum_healthy_percent = 100
  deployment_maximum_percent         = 200
  deployment_circuit_breaker {
    enable   = true
    rollback = true
  }
  # The NAT's zone, as the one-off tasks (network.egress): no traffic crosses zones.
  network_configuration {
    subnets          = local.egress_subnets
    security_groups  = [aws_security_group.tasks.id, aws_security_group.member_api.id]
    assign_public_ip = false
  }
  wait_for_steady_state = true
  depends_on            = [aws_iam_role_policy.member_api_execution, terraform_data.database_bootstrap]
}
