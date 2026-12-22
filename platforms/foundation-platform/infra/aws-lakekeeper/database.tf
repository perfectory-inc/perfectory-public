# The catalog's two databases (coordinator 2026-11-27: their own databases and logins, never the Dagster or ledger
# ones): the catalog's (Lakekeeper) and authz's (OpenFGA). Each login owns its database, so its own migrations
# create its schema (Lakekeeper's five extensions are trusted on PostgreSQL 17, and upstream's migrate creates them
# when the role has CREATE on the database). The bootstrap task makes the logins and databases as the instance's
# master user, the way infra/aws/database-bootstrap.sql makes Dagster's. Passwords are generated at apply time and
# written write-only: the state holds only the secrets' ARNs.
#
# They live on an instance of this stack's own, the contract's databases.instance: Single-AZ with automated backups and
# point-in-time restore now, Multi-AZ at launch (owner 2026-11-27), which is that one contract value, done by RDS in
# place with no data move.

locals {
  databases = local.env.databases
  own       = local.databases.instance
  # psql comes from the platform's mirror of the version contract's postgres image.
  postgres_image = "${local.platform.images.repository}@${local.versions.container_images["postgres:17-alpine"]}"
  database = {
    address         = aws_db_instance.catalog.address
    port            = aws_db_instance.catalog.port
    master_username = local.own.master_username
    master_secret   = aws_db_instance.catalog.master_user_secret[0].secret_arn
    security_group  = aws_security_group.database.id
  }
  database_address = [
    { name = "PGHOST", value = local.database.address },
    { name = "PGPORT", value = tostring(local.database.port) },
    # The server proves it is ours, as the platform's (infra/aws foundation-database.tf database_address).
    { name = "PGSSLMODE", value = "verify-full" },
    local.database_roots,
  ]
  # sqlx takes the certificates themselves from this variable; libpq and OpenFGA take a file.
  database_roots = { name = "PGSSLROOTCERT", value = file("${path.module}/../../config/rds-ca.crt") }
  # OpenFGA's image has no shell: the task's first container writes the file to a volume it mounts.
  trust = {
    container = {
      name        = "trust"
      image       = local.postgres_image
      essential   = false
      entryPoint  = ["/bin/sh", "-c"]
      command     = ["printf '%s' \"$PGSSLROOTCERT\" > /trust/rds-ca.pem"]
      environment = [local.database_roots]
      mountPoints = [{ sourceVolume = "trust", containerPath = "/trust" }]
    }
    mount = { sourceVolume = "trust", containerPath = "/trust", readOnly = true }
    file  = "/trust/rds-ca.pem"
    after = { containerName = "trust", condition = "SUCCESS" }
  }
  master_secret = local.database.master_secret
}

# The own instance: in the platform's database subnets (infra/aws), reached only by this stack's tasks.
resource "aws_security_group" "database" {
  name        = "${local.name}-database"
  description = "${local.env.title} database: PostgreSQL from the catalog, OpenFGA and the bootstrap only"
  vpc_id      = data.aws_vpc.platform.id
}

# max_connections is set, so the alarm's share of it is a number (alarms.tf) and the logins' limits fit under it.
resource "aws_db_parameter_group" "catalog" {
  name   = local.own.identifier
  family = "postgres${local.own.engine_version}"
  parameter {
    name         = "max_connections"
    value        = tostring(local.own.max_connections)
    apply_method = "pending-reboot"
  }
  dynamic "parameter" {
    for_each = local.platform.database.slow_statements.parameters
    content {
      name  = parameter.key
      value = parameter.value
    }
  }
}

# The database's own log, made before RDS would make it without a retention.
resource "aws_cloudwatch_log_group" "database" {
  name              = "/aws/rds/instance/${local.own.identifier}/postgresql"
  retention_in_days = local.platform.logs.retention_days
}

# Enhanced Monitoring's role for the own instance: RDS assumes it to write the operating-system metrics to CloudWatch
# Logs (RDSOSMetrics), with AWS's managed policy for that and nothing else (RDS user guide, Setting up Enhanced
# Monitoring).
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
      values   = [local.account]
    }
  }
}

resource "aws_iam_role" "rds_monitoring" {
  name                 = "${local.name}-rds-monitoring"
  description          = "RDS Enhanced Monitoring of ${local.own.identifier} (platform contract database.observability_reason)."
  assume_role_policy   = data.aws_iam_policy_document.rds_monitoring_assume.json
  permissions_boundary = local.workload_boundary
}

resource "aws_iam_role_policy_attachment" "rds_monitoring" {
  role       = aws_iam_role.rds_monitoring.name
  policy_arn = "arn:aws:iam::aws:policy/service-role/AmazonRDSEnhancedMonitoringRole"
}

resource "aws_db_instance" "catalog" {
  identifier                  = local.own.identifier
  engine                      = "postgres"
  engine_version              = local.own.engine_version
  instance_class              = local.own.instance_class
  allocated_storage           = local.own.allocated_storage_gb
  max_allocated_storage       = local.own.max_allocated_storage_gb
  storage_type                = "gp3"
  storage_encrypted           = true
  username                    = local.own.master_username
  manage_master_user_password = true
  parameter_group_name        = aws_db_parameter_group.catalog.name
  db_subnet_group_name        = local.platform.database.identifier
  vpc_security_group_ids      = [aws_security_group.database.id]
  publicly_accessible         = false
  multi_az                    = local.own.multi_az
  # Single-AZ, in the NAT's zone with the platform's database (platform contract network.egress.runs_zone_reason).
  availability_zone = local.own.multi_az ? null : local.platform.network.egress.nat.zone
  # Automated backups are what point-in-time restore replays (to any second of the retention window).
  backup_retention_period    = local.platform.backup.daily.retention_days
  backup_window              = local.platform.backup.daily.window_utc
  maintenance_window         = local.platform.database.maintenance_window_utc # platform contract database.windows_reason
  copy_tags_to_snapshot      = true
  auto_minor_version_upgrade = true
  deletion_protection        = true
  # What the database itself shows, as the platform's (config/aws-platform.contract.json database.observability_reason).
  monitoring_interval                   = local.platform.database.monitoring_interval_seconds
  monitoring_role_arn                   = aws_iam_role.rds_monitoring.arn
  performance_insights_enabled          = true
  performance_insights_retention_period = local.platform.database.performance_insights_retention_days
  database_insights_mode                = "standard"
  enabled_cloudwatch_logs_exports       = ["postgresql"] # platform contract database.slow_statements
  skip_final_snapshot                   = false
  final_snapshot_identifier             = "${local.own.identifier}-final"
  depends_on                            = [aws_cloudwatch_log_group.database]
  lifecycle {
    prevent_destroy = true
  }
}

resource "aws_secretsmanager_secret" "database" {
  for_each    = { catalog = local.databases.catalog, authz = local.databases.authz }
  name        = "${local.name}/${each.key}-database"
  description = "The ${each.value.username} login of the ${local.env.title} (owner of database ${each.value.name})."
  # A dev secret goes at once on destroy, so the rig can be made again under the same names.
  recovery_window_in_days = local.env.secret_recovery_days
}

ephemeral "aws_secretsmanager_random_password" "database" {
  for_each            = aws_secretsmanager_secret.database
  password_length     = 40
  exclude_punctuation = true
}

resource "aws_secretsmanager_secret_version" "database" {
  for_each  = aws_secretsmanager_secret.database
  secret_id = each.value.id
  secret_string_wo = jsonencode({
    engine   = "postgres"
    host     = local.database.address
    port     = local.database.port
    dbname   = local.databases[each.key].name
    username = local.databases[each.key].username
    password = ephemeral.aws_secretsmanager_random_password.database[each.key].random_password
  })
  secret_string_wo_version = 1
}

# The bootstrap task reaches the database and pulls its image; nothing comes in.
resource "aws_security_group" "database_bootstrap" {
  name        = "${local.name}-database-bootstrap"
  description = "${local.env.title} database bootstrap: no inbound"
  vpc_id      = data.aws_vpc.platform.id
}

resource "aws_vpc_security_group_egress_rule" "database_bootstrap" {
  for_each = {
    https    = { port = 443, cidr = "0.0.0.0/0", group = null }
    database = { port = 5432, cidr = null, group = local.database.security_group }
  }
  security_group_id            = aws_security_group.database_bootstrap.id
  ip_protocol                  = "tcp"
  from_port                    = each.value.port
  to_port                      = each.value.port
  cidr_ipv4                    = each.value.cidr
  referenced_security_group_id = each.value.group
}

# The database lets in the bootstrap, authz and catalog tasks of this stack, and nothing else of it.
resource "aws_vpc_security_group_ingress_rule" "database" {
  for_each = {
    bootstrap = aws_security_group.database_bootstrap.id
    authz     = aws_security_group.authz.id
    catalog   = aws_security_group.catalog.id
  }
  security_group_id            = local.database.security_group
  description                  = "${trimprefix(local.name, "perfectory-")} ${each.key}"
  ip_protocol                  = "tcp"
  from_port                    = 5432
  to_port                      = 5432
  referenced_security_group_id = each.value
}

resource "aws_iam_role" "database_bootstrap_execution" {
  name                 = "${local.name}-database-bootstrap-execution"
  assume_role_policy   = data.aws_iam_policy_document.ecs_tasks_assume.json
  permissions_boundary = local.workload_boundary
}

data "aws_iam_policy_document" "database_bootstrap_execution" {
  statement {
    sid       = "WriteItsLogs"
    actions   = ["logs:CreateLogStream", "logs:PutLogEvents"]
    resources = ["${aws_cloudwatch_log_group.lakekeeper.arn}:log-stream:database-bootstrap/*"]
  }
  statement {
    sid       = "InjectItsPasswords"
    actions   = ["secretsmanager:GetSecretValue"]
    resources = concat([local.master_secret], [for secret in aws_secretsmanager_secret.database : secret.arn])
  }
}

resource "aws_iam_role_policy" "database_bootstrap_execution" {
  name   = "database-bootstrap"
  role   = aws_iam_role.database_bootstrap_execution.id
  policy = data.aws_iam_policy_document.database_bootstrap_execution.json
}

resource "aws_ecs_task_definition" "database_bootstrap" {
  family                   = "${local.name}-database-bootstrap"
  requires_compatibilities = ["FARGATE"]
  network_mode             = "awsvpc"
  cpu                      = local.platform.ecs.one_off_task_size.cpu
  memory                   = local.platform.ecs.one_off_task_size.memory
  execution_role_arn       = aws_iam_role.database_bootstrap_execution.arn
  runtime_platform {
    cpu_architecture        = "ARM64"
    operating_system_family = "LINUX"
  }
  container_definitions = jsonencode([{
    name       = "bootstrap"
    image      = local.postgres_image
    essential  = true
    entryPoint = ["sh", "-c"]
    command    = ["printf '%s' \"$PGSSLROOTCERT\" > /tmp/rds-ca.pem && export PGSSLROOTCERT=/tmp/rds-ca.pem && printf '%s' \"$BOOTSTRAP_SQL\" | psql --no-psqlrc --file -"]
    environment = concat(local.database_address, [
      { name = "PGUSER", value = local.database.master_username },
      { name = "PGDATABASE", value = "postgres" },
      { name = "CATALOG_USER", value = local.databases.catalog.username },
      { name = "CATALOG_DB", value = local.databases.catalog.name },
      { name = "CATALOG_LIMIT", value = tostring(local.databases.catalog.connection_limit) },
      { name = "AUTHZ_USER", value = local.databases.authz.username },
      { name = "AUTHZ_DB", value = local.databases.authz.name },
      { name = "AUTHZ_LIMIT", value = tostring(local.databases.authz.connection_limit) },
      { name = "BOOTSTRAP_SQL", value = "${file("${path.module}/../aws/role-password.sql")}${file("${path.module}/database-bootstrap.sql")}" },
    ])
    secrets = [
      { name = "PGPASSWORD", valueFrom = "${local.master_secret}:password::" },
      { name = "CATALOG_PASSWORD", valueFrom = "${aws_secretsmanager_secret.database["catalog"].arn}:password::" },
      { name = "AUTHZ_PASSWORD", valueFrom = "${aws_secretsmanager_secret.database["authz"].arn}:password::" },
    ]
    logConfiguration = local.logs["database-bootstrap"]
  }])
  depends_on = [aws_secretsmanager_secret_version.database]
}

# Runs when its definition (its SQL is in it) or a password's version changes. A failed run stays tainted and
# the next apply runs it again.
resource "terraform_data" "database_bootstrap" {
  triggers_replace = {
    definition = aws_ecs_task_definition.database_bootstrap.revision
    passwords  = join(",", [for version in aws_secretsmanager_secret_version.database : version.secret_string_wo_version])
  }
  provisioner "local-exec" {
    interpreter = ["bash"]
    command     = local.one_off_script
    environment = {
      REGION          = local.region
      CLUSTER         = aws_ecs_cluster.lakekeeper.name
      SUBNETS         = join(",", local.egress_subnets)
      SECURITY_GROUP  = aws_security_group.database_bootstrap.id
      TASK_DEFINITION = "${aws_ecs_task_definition.database_bootstrap.family}:${aws_ecs_task_definition.database_bootstrap.revision}"
      WAIT_MINUTES    = "15"
    }
  }
  depends_on = [aws_vpc_security_group_ingress_rule.database, aws_vpc_security_group_egress_rule.database_bootstrap]
}
