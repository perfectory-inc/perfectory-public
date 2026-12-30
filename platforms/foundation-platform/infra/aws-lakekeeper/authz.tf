# OpenFGA, Lakekeeper's open-source authorizer (upstream docs authorization-openfga, v0.15.1: OpenFGA 1.11 or
# later, tested against 1.14; ours is newer for its security fixes). Its own service, so it can be stopped alone (T7). Its store lives in its own
# database (database.tf); `openfga migrate` makes the schema as a one-off task before the service starts, and
# Lakekeeper's own migrate (catalog.tf) then writes Lakekeeper's model into the store. Lakekeeper reaches it by
# gRPC over TLS (authz-tls.tf) at authz.<namespace> with a pre-shared key; nothing else can reach it.

locals {
  authz = local.env.authz
  # The version contract's pin, as compose files spell it; the task runs it by the index digest.
  authz_image = replace("ghcr.io/openfga/openfga:v1.23.1@sha256:f13741663ffebe9ad606fe9f6ed8b38120f55555cf91cdc6e7f322f642517f54", "/:[^:/@]+@/", "@")
  authz_database_environment = [
    { name = "OPENFGA_DATASTORE_ENGINE", value = "postgres" },
    # Host and database only; the login and its password come apart (they overwrite the URI's).
    { name = "OPENFGA_DATASTORE_URI", value = "postgres://${local.database.address}:${local.database.port}/${local.databases.authz.name}?sslmode=verify-full&sslrootcert=${module.database_trust.file}" },
    { name = "OPENFGA_DATASTORE_USERNAME", value = local.databases.authz.username },
    { name = "OPENFGA_LOG_FORMAT", value = "json" },
    # Warnings and errors only: at info it logged every check's whole request and answer (grpc_req_complete), two thirds
    # of the catalog's log volume (12-19); Lakekeeper's own audit lines keep who was allowed what.
    { name = "OPENFGA_LOG_LEVEL", value = "warn" },
  ]
  authz_database_secrets = [
    { name = "OPENFGA_DATASTORE_PASSWORD", valueFrom = "${aws_secretsmanager_secret.database["authz"].arn}:password::" },
  ]
}

resource "aws_secretsmanager_secret" "authz_key" {
  name                    = "${local.name}/authz-preshared-key"
  description             = "The pre-shared key the ${local.env.title} catalog presents to OpenFGA."
  recovery_window_in_days = local.env.secret_recovery_days
}

ephemeral "aws_secretsmanager_random_password" "authz_key" {
  password_length     = 48
  exclude_punctuation = true
}

resource "aws_secretsmanager_secret_version" "authz_key" {
  secret_id                = aws_secretsmanager_secret.authz_key.id
  secret_string_wo         = jsonencode({ key = ephemeral.aws_secretsmanager_random_password.authz_key.random_password })
  secret_string_wo_version = 1
}

resource "aws_security_group" "authz" {
  name        = "${local.name}-authz"
  description = "${local.env.title} OpenFGA: gRPC from the catalog only"
  vpc_id      = data.aws_vpc.platform.id
}

resource "aws_vpc_security_group_ingress_rule" "authz_from_catalog" {
  security_group_id            = aws_security_group.authz.id
  ip_protocol                  = "tcp"
  from_port                    = local.authz.plain_grpc_port
  to_port                      = local.authz.grpc_port
  referenced_security_group_id = aws_security_group.catalog.id
}

resource "aws_vpc_security_group_egress_rule" "authz" {
  for_each = {
    https    = { port = 443, cidr = "0.0.0.0/0", group = null }
    database = { port = 5432, cidr = null, group = local.database.security_group }
  }
  security_group_id            = aws_security_group.authz.id
  ip_protocol                  = "tcp"
  from_port                    = each.value.port
  to_port                      = each.value.port
  cidr_ipv4                    = each.value.cidr
  referenced_security_group_id = each.value.group
}

resource "aws_iam_role" "authz_execution" {
  name                 = "${local.name}-authz-execution"
  assume_role_policy   = data.aws_iam_policy_document.ecs_tasks_assume.json
  permissions_boundary = local.workload_boundary
}

data "aws_iam_policy_document" "authz_execution" {
  statement {
    sid       = "WriteItsLogs"
    actions   = ["logs:CreateLogStream", "logs:PutLogEvents"]
    resources = ["${aws_cloudwatch_log_group.lakekeeper.arn}:log-stream:authz*"]
  }
  statement {
    sid       = "InjectItsSecrets"
    actions   = ["secretsmanager:GetSecretValue"]
    resources = [aws_secretsmanager_secret.database["authz"].arn, aws_secretsmanager_secret.authz_key.arn, aws_secretsmanager_secret.authz_tls_key.arn]
  }
}

resource "aws_iam_role_policy" "authz_execution" {
  name   = "authz"
  role   = aws_iam_role.authz_execution.id
  policy = data.aws_iam_policy_document.authz_execution.json
}

resource "aws_ecs_task_definition" "authz_migrate" {
  family                   = "${local.name}-authz-migrate"
  requires_compatibilities = ["FARGATE"]
  network_mode             = "awsvpc"
  cpu                      = local.platform.ecs.one_off_task_size.cpu
  memory                   = local.platform.ecs.one_off_task_size.memory
  execution_role_arn       = aws_iam_role.authz_execution.arn
  runtime_platform {
    cpu_architecture        = "ARM64"
    operating_system_family = "LINUX"
  }
  volume {
    name = module.database_trust.volume
  }
  container_definitions = jsonencode([merge(module.database_trust.container, { logConfiguration = local.logs["authz-migrate"] }), {
    name      = "migrate"
    image     = local.authz_image
    essential = true
    command   = ["migrate"]
    # The login's 5 minutes a statement (database-bootstrap.sql) are for serving: an index may build for longer.
    environment      = concat(local.authz_database_environment, [{ name = "PGOPTIONS", value = "-cstatement_timeout=0" }])
    secrets          = local.authz_database_secrets
    dependsOn        = [module.database_trust.after]
    mountPoints      = [module.database_trust.mount]
    logConfiguration = local.logs["authz-migrate"]
  }])
  depends_on = [aws_secretsmanager_secret_version.database]
}

resource "terraform_data" "authz_migrate" {
  triggers_replace = {
    definition = aws_ecs_task_definition.authz_migrate.revision
  }
  provisioner "local-exec" {
    interpreter = ["bash"]
    command     = local.one_off_script
    environment = {
      REGION          = local.region
      CLUSTER         = aws_ecs_cluster.lakekeeper.name
      SUBNETS         = join(",", local.egress_subnets)
      SECURITY_GROUP  = aws_security_group.authz.id
      TASK_DEFINITION = "${aws_ecs_task_definition.authz_migrate.family}:${aws_ecs_task_definition.authz_migrate.revision}"
      WAIT_MINUTES    = "15"
    }
  }
  depends_on = [terraform_data.database_bootstrap, aws_vpc_security_group_egress_rule.authz]
}

locals {
  # Two servers in one task: the second without TLS, for the catalog that still asks there while a deploy replaces it, or
  # puts it back.
  authz_servers = {
    openfga = {
      port = local.authz.grpc_port
      environment = [
        { name = "OPENFGA_GRPC_TLS_ENABLED", value = "true" },
        { name = "OPENFGA_GRPC_TLS_CERT", value = local.authz_tls.certificate },
        { name = "OPENFGA_GRPC_TLS_KEY", value = local.authz_tls.key },
      ]
      probe = ["-tls", "-tls-ca-cert=${local.authz_tls.certificate}", "-tls-server-name=${local.authz_host}"]
    }
    openfga-plain = { port = local.authz.plain_grpc_port, environment = [], probe = [] }
  }
}

resource "aws_ecs_task_definition" "authz" {
  family                   = "${local.name}-authz"
  requires_compatibilities = ["FARGATE"]
  network_mode             = "awsvpc"
  cpu                      = local.authz.cpu
  memory                   = local.authz.memory
  execution_role_arn       = aws_iam_role.authz_execution.arn
  runtime_platform {
    cpu_architecture        = "ARM64"
    operating_system_family = "LINUX"
  }
  volume {
    name = module.database_trust.volume
  }
  container_definitions = jsonencode(concat([merge(module.database_trust.container, {
    command          = ["${local.authz_trust.command[0]} && printf '%s' \"$AUTHZ_KEY\" > ${local.authz_tls.key}"]
    environment      = local.authz_trust.environment
    secrets          = [{ name = "AUTHZ_KEY", valueFrom = aws_secretsmanager_secret.authz_tls_key.arn }]
    logConfiguration = local.logs["authz"]
    })], [for name, server in local.authz_servers : {
    name         = name
    image        = local.authz_image
    essential    = true
    command      = ["run"]
    portMappings = [{ containerPort = server.port, protocol = "tcp" }]
    environment = concat(local.authz_database_environment, [
      { name = "OPENFGA_GRPC_ADDR", value = "0.0.0.0:${server.port}" },
      # Only gRPC is served: no HTTP API, no playground.
      { name = "OPENFGA_HTTP_ENABLED", value = "false" },
      { name = "OPENFGA_PLAYGROUND_ENABLED", value = "false" },
      # Nothing reads its metrics, and the task's two servers cannot both hold their port.
      { name = "OPENFGA_METRICS_ENABLED", value = "false" },
      { name = "OPENFGA_AUTHN_METHOD", value = "preshared" },
      { name = "OPENFGA_DATASTORE_MAX_OPEN_CONNS", value = tostring(local.authz.max_open_connections) },
      { name = "OPENFGA_DATASTORE_MAX_IDLE_CONNS", value = tostring(local.authz.max_idle_connections) },
      # Opened at start and kept (PostgreSQL only): a burst never waits for new connections (T13).
      { name = "OPENFGA_DATASTORE_MIN_OPEN_CONNS", value = tostring(local.authz.min_open_connections) },
      # OpenFGA's own is 3 s: a burst of lanes is then refused where it could have waited (authz.reason).
      { name = "OPENFGA_REQUEST_TIMEOUT", value = "${local.authz.request_timeout_seconds}s" },
      # Lakekeeper's production advice for OpenFGA (upstream authorization-openfga, "OpenFGA in Production").
      { name = "OPENFGA_CACHE_CONTROLLER_ENABLED", value = "true" },
      { name = "OPENFGA_CHECK_QUERY_CACHE_ENABLED", value = "true" },
      { name = "OPENFGA_CHECK_ITERATOR_CACHE_ENABLED", value = "true" },
    ], server.environment)
    secrets = concat(local.authz_database_secrets, [
      { name = "OPENFGA_AUTHN_PRESHARED_KEYS", valueFrom = "${aws_secretsmanager_secret.authz_key.arn}:key::" },
    ])
    readonlyRootFilesystem = true
    # The image's own health probe (its Dockerfile's HEALTHCHECK); the gRPC health service needs no key. Its own
    # timeouts are 5 s, not the probe's 1 s default: a busy server is not a dead one, and stopping it under load sends
    # the load, with a cold cache, to its replacement (2026-12-09: eight replacements in a day; the contract's reason).
    healthCheck = {
      command     = concat(["CMD", "/usr/local/bin/grpc_health_probe", "-addr=127.0.0.1:${server.port}", "-connect-timeout=5s", "-rpc-timeout=5s"], server.probe)
      interval    = 15
      timeout     = 10
      retries     = 10 # the database is in its answer too: as the catalog's (catalog.tf)
      startPeriod = 30
    }
    dependsOn        = [module.database_trust.after]
    mountPoints      = [module.database_trust.mount]
    logConfiguration = local.logs["authz"]
  }]))
  depends_on = [aws_secretsmanager_secret_version.database, aws_secretsmanager_secret_version.authz_key, aws_secretsmanager_secret_version.authz_tls_key]
}

resource "aws_service_discovery_service" "authz" {
  name = "authz"
  dns_config {
    namespace_id   = aws_service_discovery_private_dns_namespace.lakekeeper.id
    routing_policy = "MULTIVALUE"
    dns_records {
      type = "A"
      ttl  = 10
    }
  }
}

resource "aws_ecs_service" "authz" {
  name                               = "${local.name}-authz"
  cluster                            = aws_ecs_cluster.lakekeeper.id
  task_definition                    = aws_ecs_task_definition.authz.arn
  desired_count                      = local.authz.desired_count
  launch_type                        = "FARGATE"
  platform_version                   = "LATEST"
  propagate_tags                     = "SERVICE"
  deployment_minimum_healthy_percent = 100
  deployment_maximum_percent         = 200
  deployment_circuit_breaker {
    enable   = true
    rollback = true
  }
  network_configuration {
    subnets          = local.service_subnets
    security_groups  = [aws_security_group.authz.id]
    assign_public_ip = false
  }
  service_registries {
    registry_arn = aws_service_discovery_service.authz.arn
  }
  wait_for_steady_state = true
  depends_on            = [terraform_data.authz_migrate, aws_iam_role_policy.authz_execution]
  # T7 stops this service by hand (desired count 0) and starts it again; an apply puts the declared count back.
}
