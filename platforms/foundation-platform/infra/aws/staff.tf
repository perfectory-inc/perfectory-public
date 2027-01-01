# The staff plane on AWS (scale-ledger S05; owner 2026-12-04 Q1: its own service, apart from identity; W127 plan §2.2-2.3; contract
# `staff`): one task of foundation-api and the Dawneer console on the task's loopback, as the data host ran them until W130e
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
# the map-edit token and the operator switches' Dagster path.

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
  staff_database = "${data.aws_db_instance.platform.address}:${data.aws_db_instance.platform.port}/${local.foundation.name}"
  # identity-api on the task's loopback (the container "identity" below).
  staff_identity_api = "http://127.0.0.1:${local.identity_service.api_port}"
  # The console's cutover (contract staff.console_cutover, W130c): the task joins the console tunnel and writes map edits
  # with its own token; the host's deploy stops its console in the same release.
  staff_cutover          = local.staff_runs && local.staff.console_cutover
  staff_map_edit_slot    = "FOUNDATION_PLATFORM_MAP_EDIT_STAFF_WRITE_TOKEN"
  staff_map_edit_gateway = jsondecode(file("${path.module}/../../config/r2-connections.contract.json")).map_edit_gateway
  staff_map_edit_url     = "https://${local.staff_map_edit_gateway.public_hostname}${local.staff_map_edit_gateway.request_path.prefix}"
  staff_cutover_secrets  = local.staff_cutover ? [data.aws_secretsmanager_secret.staff_tunnel.arn, aws_secretsmanager_secret.source[local.staff_map_edit_slot].arn] : []
}

# The console tunnel's token: infra/identity-edge owns the secret and writes it.
data "aws_secretsmanager_secret" "staff_tunnel" {
  name = local.staff.tunnel_secret

  lifecycle {
    enabled = local.staff_cutover
  }
}

# cloudflared's connections to Cloudflare's edge (identity-config.tf says why the port is the bound).
resource "aws_vpc_security_group_egress_rule" "staff_tunnel" {
  for_each          = toset(local.staff_cutover ? ["tcp", "udp"] : [])
  security_group_id = aws_security_group.staff.id
  ip_protocol       = each.key
  from_port         = local.tunnel_edge_port
  to_port           = local.tunnel_edge_port
  cidr_ipv4         = "0.0.0.0/0"
}

resource "aws_cloudwatch_log_group" "staff" {
  name              = local.staff_service.log_group
  retention_in_days = local.contract.logs.retention_days
}

# The staff task: nothing comes in; out through the tasks' group (TLS, the database) and to identity-api's port.
resource "aws_security_group" "staff" {
  name        = "${local.project}-staff"
  description = "The staff plane task: no inbound; out to the console tunnel edge at the cutover"
  vpc_id      = data.aws_vpc.platform.id
}

# Execution: pull, write the logs, inject the secrets (the runtime role's, the session login's and identity-api's
# passwords; the configuration's project id and the console's client). The task's own role opens ECS Exec, the way in until the window.
resource "aws_iam_role" "staff_execution" {
  name                 = "${local.project}-staff-execution"
  assume_role_policy   = data.aws_iam_policy_document.ecs_tasks_assume.json
  permissions_boundary = local.workload_boundary

  lifecycle {
    enabled = local.staff_runs
  }
}

resource "aws_iam_role_policy_attachment" "staff_execution" {
  role       = aws_iam_role.staff_execution.name
  policy_arn = "arn:aws:iam::aws:policy/service-role/AmazonECSTaskExecutionRolePolicy"

  lifecycle {
    enabled = local.staff_runs
  }
}

# What foundation-api reads identity-api's record of staff rights with, over the task's loopback, for the audit chain. The
# staff task's execution role alone reads it, for both.
ephemeral "aws_secretsmanager_random_password" "identity_audit_reader" {
  password_length     = 48
  exclude_punctuation = true
}

resource "aws_ssm_parameter" "identity_audit_reader" {
  name             = "/${local.project}/identity-audit-reader"
  description      = "The secret foundation-api sends identity-api for its record of staff rights; minted by the stack."
  type             = "SecureString"
  value_wo         = ephemeral.aws_secretsmanager_random_password.identity_audit_reader.random_password
  value_wo_version = 1
}

data "aws_iam_policy_document" "staff_execution" {
  statement {
    sid       = "InjectItsSecrets"
    actions   = ["secretsmanager:GetSecretValue"]
    resources = concat([data.aws_secretsmanager_secret.foundation_staff.arn, aws_secretsmanager_secret.identity_results.arn, data.aws_secretsmanager_secret.identity_database.arn], local.staff_cutover_secrets)
  }
  statement {
    sid       = "InjectTheStaffRights"
    actions   = ["ssm:GetParameters"]
    resources = [aws_ssm_parameter.identity_staff_rights.arn, aws_ssm_parameter.identity_audit_reader.arn]
  }
}

resource "aws_iam_role_policy" "staff_execution" {
  name   = "staff-execution"
  role   = aws_iam_role.staff_execution.id
  policy = data.aws_iam_policy_document.staff_execution.json

  lifecycle {
    enabled = local.staff_runs
  }
}

resource "aws_iam_role" "staff" {
  name                 = "${local.project}-staff"
  assume_role_policy   = data.aws_iam_policy_document.ecs_tasks_assume.json
  permissions_boundary = local.workload_boundary

  lifecycle {
    enabled = local.staff_runs
  }
}

# foundation-api asks the R2 credential vendor through its own alias for the keys it keeps what staff decide with.
resource "aws_lambda_alias" "staff_decisions" {
  name             = local.staff.decisions.vend_alias
  function_name    = aws_lambda_function.r2_vend.function_name
  function_version = aws_lambda_function.r2_vend.version
}

data "aws_iam_policy_document" "staff" {
  statement {
    sid       = "AskTheVendorForTheDecisionsKeys"
    actions   = ["lambda:InvokeFunction"]
    resources = [aws_lambda_alias.staff_decisions.arn]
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

resource "aws_iam_role_policy" "staff" {
  name   = "staff"
  role   = aws_iam_role.staff.id
  policy = data.aws_iam_policy_document.staff.json

  lifecycle {
    enabled = local.staff_runs
  }
}

resource "aws_ecs_task_definition" "staff" {
  family                   = local.staff_service.name
  skip_destroy             = true # scripts/deploy/service_back.py runs it again
  requires_compatibilities = ["FARGATE"]
  network_mode             = "awsvpc"
  cpu                      = local.staff_service.size.cpu
  memory                   = local.staff_service.size.memory
  task_role_arn            = aws_iam_role.staff.arn
  execution_role_arn       = aws_iam_role.staff_execution.arn
  runtime_platform {
    cpu_architecture        = "ARM64"
    operating_system_family = "LINUX"
  }
  volume {
    name = module.database_trust.volume
  }
  container_definitions = jsonencode(concat([
    merge(module.database_trust.container, { logConfiguration = local.staff_logs }),
    {
      # identity-api, as the identity service ran it but on the loopback beside its one caller:
      # it verifies Zitadel's access tokens for the configuration's project with the issuer's published keys and
      # answers foundation-api's session and policy questions over the identity ledger. Its database password reaches
      # sqlx as PGPASSWORD (sqlx-postgres 0.8.6 takes it when the URL names none). Ready = its database and its
      # verifier configuration, never the issuer.
      name      = "identity"
      image     = var.identity_image
      essential = true
      environment = [
        { name = "IDENTITY_API_BIND_ADDR", value = "127.0.0.1:${local.identity_service.api_port}" },
        { name = "IDENTITY_DATABASE_URL", value = "postgres://${local.identity.database.api}@${data.aws_db_instance.platform.address}:${data.aws_db_instance.platform.port}/${local.identity.database.name}?sslmode=verify-full&sslrootcert=${module.database_trust.file}" },
        { name = "IDENTITY_ZITADEL_ISSUER_URL", value = "${local.identity_issuer.scheme}://${local.identity_issuer.host}" },
        # Staff accounts are changed over Zitadel's private name.
        { name = "IDENTITY_ZITADEL_INTERNAL_URL", value = local.identity_internal_url },
      ]
      secrets = [
        { name = "PGPASSWORD", valueFrom = "${data.aws_secretsmanager_secret.identity_database.arn}:api::" },
        { name = "IDENTITY_API_AUDIENCE", valueFrom = "${aws_secretsmanager_secret.identity_results.arn}:project_id::" },
        { name = "IDENTITY_STAFF_DIRECTORY", valueFrom = aws_ssm_parameter.identity_staff_rights.arn },
        { name = "IDENTITY_AUDIT_READER", valueFrom = aws_ssm_parameter.identity_audit_reader.arn },
      ]
      dependsOn        = [module.database_trust.after]
      mountPoints      = [module.database_trust.mount]
      linuxParameters  = { initProcessEnabled = true }
      healthCheck      = merge(local.health_check, { command = local.health_commands["identity-api"], startPeriod = 30 })
      logConfiguration = local.staff_logs
    },
    {
      # foundation-api's settings, on the task's loopback: only the console calls it. Its
      # password reaches sqlx as PGPASSWORD (the URL names none). A run-now is its ledger row,
      # which the code location's sensor operator_run_now starts.
      name      = "api"
      image     = var.runtime_image
      essential = true
      environment = concat([
        { name = "MALLOC_ARENA_MAX", value = "2" },
        # Its own role (contract database.foundation.staff_username): the runtime role's rights and alone what staff ask for and decide.
        { name = "DATABASE_URL", value = "postgres://${local.foundation.staff_username}@${local.staff_database}?sslmode=verify-full&sslrootcert=${module.database_trust.file}&application_name=foundation-api" },
        { name = "FOUNDATION_PLATFORM_API_BIND_ADDR", value = "127.0.0.1:${local.staff_service.api_port}" },
        # Its pool, from the instance's one connection budget (contract database.connection_budget).
        { name = "FOUNDATION_PLATFORM_DB_MAX_CONNECTIONS", value = tostring(local.contract.database.connection_budget.clients.staff_foundation_api.per_task) },
        { name = "IDENTITY_API_BASE_URL", value = local.staff_identity_api },
        { name = "ZITADEL_ISSUER_URL", value = "${local.identity_issuer.scheme}://${local.identity_issuer.host}" },
        { name = "FOUNDATION_PLATFORM_API_STORAGE_VENDOR", value = aws_lambda_function.r2_vend.function_name },
        { name = "FOUNDATION_PLATFORM_API_STORAGE_VENDOR_ALIAS", value = aws_lambda_alias.staff_decisions.name },
        { name = "RUST_LOG", value = local.contract.logs.level },
        ], local.staff_cutover ? [
        # The map-edit gateway, with this caller's own token (contract staff.map_edit_write_slot).
        { name = "FOUNDATION_PLATFORM_MAP_EDIT_GATEWAY_BASE_URL", value = local.staff_map_edit_url },
      ] : [])
      secrets = concat([
        { name = "PGPASSWORD", valueFrom = "${data.aws_secretsmanager_secret.foundation_staff.arn}:password::" },
        { name = "FOUNDATION_PLATFORM_ZITADEL_AUDIENCE", valueFrom = "${aws_secretsmanager_secret.identity_results.arn}:project_id::" },
        { name = "IDENTITY_AUDIT_READER", valueFrom = aws_ssm_parameter.identity_audit_reader.arn },
        ], local.staff_cutover ? [
        { name = "FOUNDATION_PLATFORM_MAP_EDIT_WRITE_TOKEN", valueFrom = aws_secretsmanager_secret.source[local.staff_map_edit_slot].arn },
      ] : [])
      dependsOn        = [{ containerName = "identity", condition = "HEALTHY" }]
      mountPoints      = [module.database_trust.mount]
      linuxParameters  = { initProcessEnabled = true }
      healthCheck      = merge(local.health_check, { command = local.health_commands["foundation-api"], startPeriod = 30 })
      logConfiguration = local.staff_logs
    },
    {
      # Next's server for the console's pages and its relay. It reads its settings and its tables when it starts, and stops
      # without them.
      name      = "console"
      image     = var.console_image
      essential = true
      # Past it this container alone starts again, not the API beside it. Node keeps its heap under half of it.
      memory = 256
      environment = [
        { name = "HOSTNAME", value = "127.0.0.1" },
        { name = "PORT", value = tostring(local.staff_service.console_port) },
        { name = "NODE_OPTIONS", value = "--max-old-space-size=128" },
        { name = "DAWNEER_PUBLIC_BASE_URL", value = local.staff.public_base_url },
        { name = "DAWNEER_ZITADEL_ISSUER_URL", value = "${local.identity_issuer.scheme}://${local.identity_issuer.host}" },
        { name = "DAWNEER_ZITADEL_INTERNAL_URL", value = local.identity_internal_url },
        { name = "DAWNEER_FOUNDATION_API_BASE_URL", value = "http://127.0.0.1:${local.staff_service.api_port}" },
        { name = "DAWNEER_IDENTITY_API_BASE_URL", value = local.staff_identity_api },
        # Listing review goes to the listing API through the API edge, which passes the staff token on.
        { name = "DAWNEER_LISTING_API_BASE_URL", value = "https://${local.contract.api_edge.hostname}" },
        # The papers a reviewer sees: signed addresses of the members' papers' bucket (member-papers.tf).
        { name = "DAWNEER_DOCUMENT_PHOTO_ORIGIN", value = local.member_documents_origin },
        # A listing's own page is on the member site.
        { name = "DAWNEER_GONGZZANG_BASE_URL", value = regex("^https://[^/]+", local.gongzzang_callback) },
        { name = "DAWNEER_DATABASE_URL", value = "postgres://${local.staff.session_username}@${local.staff_database}?sslmode=verify-full&sslrootcert=${module.database_trust.file}&application_name=dawneer" },
      ]
      secrets = [
        { name = "PGPASSWORD", valueFrom = "${data.aws_secretsmanager_secret.foundation_staff.arn}:session_password::" },
        { name = "DAWNEER_ZITADEL_PROJECT_ID", valueFrom = "${aws_secretsmanager_secret.identity_results.arn}:project_id::" },
        { name = "DAWNEER_ZITADEL_ORG_ID", valueFrom = "${aws_secretsmanager_secret.identity_results.arn}:staff_org_id::" },
        { name = "OIDC_CLIENT_ID", valueFrom = "${aws_secretsmanager_secret.identity_results.arn}:${local.staff.console_name}_client_id::" },
        { name = "OIDC_CLIENT_SECRET", valueFrom = "${aws_secretsmanager_secret.identity_results.arn}:${local.staff.console_name}_client_secret::" },
      ]
      dependsOn        = [{ containerName = "api", condition = "HEALTHY" }]
      mountPoints      = [module.database_trust.mount]
      linuxParameters  = { initProcessEnabled = true }
      healthCheck      = merge(local.health_check, { command = local.health_commands["console"], startPeriod = 30 })
      logConfiguration = local.staff_logs
    },
    ], local.staff_cutover ? [
    {
      # The console tunnel's second connector (infra/identity-edge routes console.perfectory.io to 127.0.0.1:3120, where this
      # task's Dawneer listens as the host's did); healthy only while a connection to the edge is registered.
      name        = "cloudflared"
      image       = local.identity_images.cloudflared
      essential   = true
      command     = ["tunnel", "--no-autoupdate", "run"]
      environment = local.tunnel_environment
      secrets     = [{ name = "TUNNEL_TOKEN", valueFrom = data.aws_secretsmanager_secret.staff_tunnel.arn }]
      # After the console it serves: ECS stops the tunnel first, then the console.
      dependsOn        = [{ containerName = "console", condition = "HEALTHY" }]
      healthCheck      = merge(local.health_check, { command = ["CMD", "/usr/local/bin/cloudflared", "tunnel", "--metrics", local.tunnel_metrics, "ready"], startPeriod = 30 })
      logConfiguration = local.staff_logs
    },
  ] : []))

  lifecycle {
    enabled = local.staff_runs
  }
}

resource "aws_ecs_service" "staff" {
  name                               = local.staff_service.name
  cluster                            = aws_ecs_cluster.platform.id
  task_definition                    = aws_ecs_task_definition.staff.arn
  desired_count                      = 1
  launch_type                        = "FARGATE"
  platform_version                   = "LATEST"
  enable_execute_command             = true
  propagate_tags                     = "SERVICE"
  deployment_minimum_healthy_percent = 100
  deployment_maximum_percent         = 200
  deployment_circuit_breaker {
    enable   = local.deployment_circuit_breaker.enable
    rollback = local.deployment_circuit_breaker.rollback
  }
  network_configuration {
    subnets          = local.egress_subnets
    security_groups  = [data.aws_security_group.tasks.id, aws_security_group.staff.id]
    assign_public_ip = false
  }
  # A green apply means the new task runs.
  wait_for_steady_state = true
  force_new_deployment  = true
  # A new session password or identity configuration reaches the task at its next start.
  triggers = {
    database_password = local.database.password_versions.identity_database
    staff_password    = local.database.password_versions.foundation_staff
    configuration     = local.identity_configuration
  }
  # After the identity configuration: the task reads its results' keys (a new one is there only once it has run).
  depends_on = [aws_ecs_service.identity, terraform_data.identity_config, aws_iam_role_policy.staff_execution]

  lifecycle {
    enabled = local.staff_runs
  }
}
