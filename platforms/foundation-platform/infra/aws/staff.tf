# The staff plane on AWS (owner 2026-12-04 Q1: its own service, apart from identity; W127 plan §2.2-2.3; contract
# `staff`): one task of foundation-api and the Dawneer console on the task's loopback, as compose.console.yml runs them
# on the data host. foundation-api reads and writes the platform instance's foundation database as its runtime role and
# asks identity-api for the staff's sessions and decisions: identity-api runs in this task too, on the loopback, because
# foundation-api takes an identity address only over HTTPS or on the loopback (identity_token_verifier.rs
# parse_secure_endpoint_url; 2026-12-10 a private name over plain HTTP stopped every start). Dawneer keeps its
# sessions in the same database under its own login and signs the staff in at the public issuer.
#
# It runs once the release carries both images and the issuer serves (contract identity.serving), a release after that
# (contract staff.serving): Dawneer reads the issuer's discovery document when it starts and stops without it, and the
# issuer's DNS is the cloudflare apply's, which may land after this apply. Until the window (W130 P3) nothing outside the VPC
# reaches it: no tunnel, no port; staff reach it through ECS Exec port forwarding. The window adds the console tunnel,
# the map-edit token and the operator switches' Dagster path (the webserver's private name), and moves the host's human-decision tables
# (config/table-moves.contract.json).

locals {
  staff         = local.contract.staff
  staff_service = local.staff.service
  staff_runs    = var.runtime_image != null && var.console_image != null && local.identity_runs && local.identity.serving && local.staff.serving
  staff_logs = {
    logDriver = "awslogs"
    options = {
      awslogs-group         = aws_cloudwatch_log_group.staff.name
      awslogs-region        = local.contract.region
      awslogs-stream-prefix = local.staff_service.log_prefix
    }
  }
  staff_database = "${aws_db_instance.platform.address}:${aws_db_instance.platform.port}/${local.foundation.name}"
  # identity-api on the task's loopback (the container "identity" below).
  staff_identity_api = "http://127.0.0.1:${local.identity_service.api_port}"
  # The console's cutover (contract staff.console_cutover, W130c): the task joins the console tunnel and writes map edits
  # with its own token; the host's deploy stops its console in the same release.
  staff_cutover         = local.staff_runs && local.staff.console_cutover
  staff_tunnel_metrics  = "127.0.0.1:20241"
  staff_map_edit_slot   = "FOUNDATION_PLATFORM_MAP_EDIT_STAFF_WRITE_TOKEN"
  staff_map_edit_url    = "https://${jsondecode(file("${path.module}/../../config/r2-connections.contract.json")).map_edit_gateway.public_hostname}"
  staff_cutover_secrets = local.staff_cutover ? [data.aws_secretsmanager_secret.staff_tunnel[0].arn, aws_secretsmanager_secret.source[local.staff_map_edit_slot].arn] : []
}

# The console tunnel's token: infra/identity-edge owns the secret and writes it.
data "aws_secretsmanager_secret" "staff_tunnel" {
  count = local.staff_cutover ? 1 : 0
  name  = local.staff.tunnel_secret
}

# cloudflared's connections to Cloudflare's edge (identity-config.tf says why the port is the bound).
resource "aws_vpc_security_group_egress_rule" "staff_tunnel" {
  for_each          = toset(local.staff_cutover ? ["tcp", "udp"] : [])
  security_group_id = aws_security_group.staff.id
  ip_protocol       = each.key
  from_port         = 7844
  to_port           = 7844
  cidr_ipv4         = "0.0.0.0/0"
}

# foundation-api's operator switches go to the AWS Dagster's webserver (run-now, stop; root ADR-0565 §4, W130d):
# out to its port from this group, in to it from this group only.
resource "aws_vpc_security_group_egress_rule" "staff_dagster" {
  count                        = local.staff_cutover ? 1 : 0
  security_group_id            = aws_security_group.staff.id
  ip_protocol                  = "tcp"
  from_port                    = local.dagster_webserver_port
  to_port                      = local.dagster_webserver_port
  referenced_security_group_id = aws_security_group.webserver.id
}

resource "aws_vpc_security_group_ingress_rule" "webserver_from_staff" {
  count                        = local.staff_cutover ? 1 : 0
  security_group_id            = aws_security_group.webserver.id
  ip_protocol                  = "tcp"
  from_port                    = local.dagster_webserver_port
  to_port                      = local.dagster_webserver_port
  referenced_security_group_id = aws_security_group.staff.id
}

resource "aws_cloudwatch_log_group" "staff" {
  name              = "/perfectory-platform/staff"
  retention_in_days = 30
}

# Dawneer's session login (contract staff.session_username): the bootstrap task sets it (foundation-bootstrap.sql), the
# console logs in with it. A new password: raise the version and apply; the bootstrap sets it and the service restarts.
resource "aws_secretsmanager_secret" "staff_session" {
  name        = local.staff.session_secret
  description = "The password of the staff console's session login on the foundation database."
}

ephemeral "aws_secretsmanager_random_password" "staff_session" {
  password_length     = 40
  exclude_punctuation = true
}

resource "aws_secretsmanager_secret_version" "staff_session" {
  secret_id                = aws_secretsmanager_secret.staff_session.id
  secret_string_wo         = jsonencode({ password = ephemeral.aws_secretsmanager_random_password.staff_session.random_password })
  secret_string_wo_version = 1
}

# The staff task: nothing comes in; out through the tasks' group (TLS, the database) and to identity-api's port.
resource "aws_security_group" "staff" {
  name        = "perfectory-platform-staff"
  description = "The staff plane task: no inbound; out to the console tunnel edge at the cutover"
  vpc_id      = aws_vpc.platform.id
}

# Execution: pull, write the logs, inject the secrets (the runtime role's, the session login's and identity-api's
# passwords; the configuration's project id and the console's client). The task's own role opens ECS Exec, the way in until the window.
resource "aws_iam_role" "staff_execution" {
  count                = local.staff_runs ? 1 : 0
  name                 = "perfectory-platform-staff-execution"
  assume_role_policy   = data.aws_iam_policy_document.ecs_tasks_assume.json
  permissions_boundary = local.workload_boundary
}

resource "aws_iam_role_policy_attachment" "staff_execution" {
  count      = local.staff_runs ? 1 : 0
  role       = aws_iam_role.staff_execution[0].name
  policy_arn = "arn:aws:iam::aws:policy/service-role/AmazonECSTaskExecutionRolePolicy"
}

data "aws_iam_policy_document" "staff_execution" {
  statement {
    sid       = "InjectItsSecrets"
    actions   = ["secretsmanager:GetSecretValue"]
    resources = concat([aws_secretsmanager_secret.foundation_runtime.arn, aws_secretsmanager_secret.staff_session.arn, aws_secretsmanager_secret.identity_results.arn, aws_secretsmanager_secret.identity_database.arn], local.staff_cutover_secrets)
  }
}

resource "aws_iam_role_policy" "staff_execution" {
  count  = local.staff_runs ? 1 : 0
  name   = "staff-execution"
  role   = aws_iam_role.staff_execution[0].id
  policy = data.aws_iam_policy_document.staff_execution.json
}

resource "aws_iam_role" "staff" {
  count                = local.staff_runs ? 1 : 0
  name                 = "perfectory-platform-staff"
  assume_role_policy   = data.aws_iam_policy_document.ecs_tasks_assume.json
  permissions_boundary = local.workload_boundary
}

data "aws_iam_policy_document" "staff" {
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

resource "aws_iam_role_policy" "staff" {
  count  = local.staff_runs ? 1 : 0
  name   = "staff"
  role   = aws_iam_role.staff[0].id
  policy = data.aws_iam_policy_document.staff.json
}

resource "aws_ecs_task_definition" "staff" {
  count                    = local.staff_runs ? 1 : 0
  family                   = local.staff_service.name
  requires_compatibilities = ["FARGATE"]
  network_mode             = "awsvpc"
  cpu                      = local.staff_service.size.cpu
  memory                   = local.staff_service.size.memory
  task_role_arn            = aws_iam_role.staff[0].arn
  execution_role_arn       = aws_iam_role.staff_execution[0].arn
  runtime_platform {
    cpu_architecture        = "ARM64"
    operating_system_family = "LINUX"
  }
  container_definitions = jsonencode(concat([
    {
      # identity-api, as the identity service ran it (identity ADR-0641) but on the loopback beside its one caller:
      # it verifies Zitadel's access tokens for the configuration's project with the issuer's published keys and
      # answers foundation-api's session and policy questions over the identity ledger. Its database password reaches
      # sqlx as PGPASSWORD (sqlx-postgres 0.8.6 takes it when the URL names none). Ready = its database and its
      # verifier configuration, never the issuer.
      name      = "identity"
      image     = var.identity_image
      essential = true
      environment = [
        { name = "IDENTITY_API_BIND_ADDR", value = "127.0.0.1:${local.identity_service.api_port}" },
        { name = "IDENTITY_DATABASE_URL", value = "postgres://${local.identity.database.api}@${aws_db_instance.platform.address}:${aws_db_instance.platform.port}/${local.identity.database.name}?sslmode=require" },
        { name = "IDENTITY_ZITADEL_ISSUER_URL", value = "${local.identity_issuer.scheme}://${local.identity_issuer.host}" },
      ]
      secrets = [
        { name = "PGPASSWORD", valueFrom = "${aws_secretsmanager_secret.identity_database.arn}:api::" },
        { name = "IDENTITY_API_AUDIENCE", valueFrom = "${aws_secretsmanager_secret.identity_results.arn}:project_id::" },
      ]
      linuxParameters  = { initProcessEnabled = true }
      healthCheck      = { command = ["CMD", "/usr/local/bin/identity-api", "--healthcheck"], interval = 15, timeout = 5, retries = 4, startPeriod = 30 }
      logConfiguration = local.staff_logs
    },
    {
      # The host's foundation-api settings (docker-compose.yml), on the task's loopback: only the console calls it. Its
      # password reaches sqlx as PGPASSWORD (the URL names none). With no switch directory its operator switches go to
      # the AWS Dagster's webserver (dagster_switch_board.rs): run-now and stop; the rest are refused unrecorded.
      name      = "api"
      image     = var.runtime_image
      essential = true
      environment = concat([
        { name = "MALLOC_ARENA_MAX", value = "2" },
        { name = "DATABASE_URL", value = "postgres://${local.foundation.runtime_username}@${local.staff_database}?sslmode=require&application_name=foundation-api" },
        { name = "FOUNDATION_PLATFORM_API_BIND_ADDR", value = "127.0.0.1:${local.staff_service.api_port}" },
        { name = "IDENTITY_API_BASE_URL", value = local.staff_identity_api },
        { name = "ZITADEL_ISSUER_URL", value = "${local.identity_issuer.scheme}://${local.identity_issuer.host}" },
        { name = "RUST_LOG", value = "info" },
        ], local.staff_cutover ? [
        # The map-edit gateway, with this caller's own token (contract staff.map_edit_write_slot).
        { name = "FOUNDATION_PLATFORM_MAP_EDIT_GATEWAY_BASE_URL", value = local.staff_map_edit_url },
        # The operator switches' Dagster: the webserver's private name (dagster.tf); a run-now launches the lane's job.
        { name = "FOUNDATION_PLATFORM_DAGSTER_API_URL", value = "http://${aws_service_discovery_service.webserver.name}.${local.dagster.namespace}:${local.dagster_webserver_port}" },
      ] : [])
      secrets = concat([
        { name = "PGPASSWORD", valueFrom = "${aws_secretsmanager_secret.foundation_runtime.arn}:password::" },
        { name = "FOUNDATION_PLATFORM_ZITADEL_AUDIENCE", valueFrom = "${aws_secretsmanager_secret.identity_results.arn}:project_id::" },
        ], local.staff_cutover ? [
        { name = "FOUNDATION_PLATFORM_MAP_EDIT_WRITE_TOKEN", valueFrom = aws_secretsmanager_secret.source[local.staff_map_edit_slot].arn },
      ] : [])
      dependsOn        = [{ containerName = "identity", condition = "HEALTHY" }]
      linuxParameters  = { initProcessEnabled = true }
      healthCheck      = { command = ["CMD", "/usr/local/bin/foundation-api", "--healthcheck"], interval = 15, timeout = 5, retries = 4, startPeriod = 30 }
      logConfiguration = local.staff_logs
    },
    {
      # compose.console.yml's settings. Its image has no probe of its own; it reads the issuer's discovery document
      # when it starts and stops without it, so a running console has its issuer and its database.
      name      = "console"
      image     = var.console_image
      essential = true
      environment = [
        { name = "DAWNEER_BIND", value = "127.0.0.1:${local.staff_service.console_port}" },
        { name = "DAWNEER_PUBLIC_BASE_URL", value = local.staff.public_base_url },
        { name = "DAWNEER_ZITADEL_ISSUER_URL", value = "${local.identity_issuer.scheme}://${local.identity_issuer.host}" },
        { name = "DAWNEER_FOUNDATION_API_BASE_URL", value = "http://127.0.0.1:${local.staff_service.api_port}" },
        { name = "DAWNEER_DATABASE_URL", value = "postgres://${local.staff.session_username}@${local.staff_database}?sslmode=require&application_name=dawneer" },
        { name = "RUST_LOG", value = "info" },
      ]
      secrets = [
        { name = "PGPASSWORD", valueFrom = "${aws_secretsmanager_secret.staff_session.arn}:password::" },
        { name = "DAWNEER_ZITADEL_PROJECT_ID", valueFrom = "${aws_secretsmanager_secret.identity_results.arn}:project_id::" },
        { name = "OIDC_CLIENT_ID", valueFrom = "${aws_secretsmanager_secret.identity_results.arn}:${local.staff.console_name}_client_id::" },
        { name = "OIDC_CLIENT_SECRET", valueFrom = "${aws_secretsmanager_secret.identity_results.arn}:${local.staff.console_name}_client_secret::" },
      ]
      dependsOn        = [{ containerName = "api", condition = "HEALTHY" }]
      linuxParameters  = { initProcessEnabled = true }
      logConfiguration = local.staff_logs
    },
    ], local.staff_cutover ? [
    {
      # The console tunnel's second connector (infra/edge routes console.perfectory.io to 127.0.0.1:3120, where this
      # task's Dawneer listens as the host's did); healthy only while a connection to the edge is registered.
      name             = "cloudflared"
      image            = local.identity_images.cloudflared
      essential        = true
      command          = ["tunnel", "--no-autoupdate", "run"]
      environment      = [{ name = "TUNNEL_METRICS", value = local.staff_tunnel_metrics }]
      secrets          = [{ name = "TUNNEL_TOKEN", valueFrom = data.aws_secretsmanager_secret.staff_tunnel[0].arn }]
      dependsOn        = [{ containerName = "api", condition = "HEALTHY" }]
      healthCheck      = { command = ["CMD", "/usr/local/bin/cloudflared", "tunnel", "--metrics", local.staff_tunnel_metrics, "ready"], interval = 15, timeout = 5, retries = 4, startPeriod = 30 }
      logConfiguration = local.staff_logs
    },
  ] : []))
}

resource "aws_ecs_service" "staff" {
  count                              = local.staff_runs ? 1 : 0
  name                               = local.staff_service.name
  cluster                            = aws_ecs_cluster.platform.id
  task_definition                    = aws_ecs_task_definition.staff[0].arn
  desired_count                      = 1
  launch_type                        = "FARGATE"
  platform_version                   = "LATEST"
  enable_execute_command             = true
  propagate_tags                     = "SERVICE"
  deployment_minimum_healthy_percent = 100
  deployment_maximum_percent         = 200
  deployment_circuit_breaker {
    enable   = true
    rollback = true
  }
  network_configuration {
    subnets          = [for subnet in aws_subnet.private : subnet.id]
    security_groups  = [aws_security_group.tasks.id, aws_security_group.staff.id]
    assign_public_ip = false
  }
  # A green apply means the new task runs.
  wait_for_steady_state = true
  # A new session password or identity configuration reaches the task at its next start.
  triggers = {
    session_password  = aws_secretsmanager_secret_version.staff_session.secret_string_wo_version
    database_password = aws_secretsmanager_secret_version.identity_database.secret_string_wo_version
    configuration     = local.identity_configuration
  }
  depends_on = [terraform_data.database_bootstrap, terraform_data.database_migrate, aws_ecs_service.identity, aws_iam_role_policy.staff_execution]
}
