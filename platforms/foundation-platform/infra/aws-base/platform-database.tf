# The platform's database instance: its subnets, settings and log, the two security groups around it, Dagster's own login,
# and the alarms on it. What runs in it is foundation-database.tf's; names and sizes are the contract's (database, alarms).

# The service and its run tasks: nothing comes in; out to the internet over TLS and to the database.
resource "aws_security_group" "tasks" {
  provider    = aws.shared
  name        = "${local.project}-tasks"
  description = "Dagster service and run tasks: no inbound"
  vpc_id      = aws_vpc.platform.id
}

resource "aws_vpc_security_group_egress_rule" "tasks_https" {
  security_group_id = aws_security_group.tasks.id
  ip_protocol       = "tcp"
  from_port         = 443
  to_port           = 443
  cidr_ipv4         = "0.0.0.0/0"
}

resource "aws_vpc_security_group_egress_rule" "tasks_database" {
  security_group_id            = aws_security_group.tasks.id
  ip_protocol                  = "tcp"
  from_port                    = 5432
  to_port                      = 5432
  referenced_security_group_id = aws_security_group.database.id
}

resource "aws_security_group" "database" {
  name        = "${local.project}-database"
  description = "Postgres: from the tasks only"
  vpc_id      = aws_vpc.platform.id
}

resource "aws_vpc_security_group_ingress_rule" "database_from_tasks" {
  security_group_id            = aws_security_group.database.id
  ip_protocol                  = "tcp"
  from_port                    = 5432
  to_port                      = 5432
  referenced_security_group_id = aws_security_group.tasks.id
}

resource "aws_db_subnet_group" "platform" {
  name       = local.database.identifier
  subnet_ids = [for subnet in aws_subnet.private : subnet.id]
}

# max_connections is set, so the run queue's limit (orchestration/deploy/dagster.yaml) and the
# connections alarm below are numbers of the contract's, not of RDS's memory formula. Static: it takes effect when
# the instance restarts, which a change of its class does.
resource "aws_db_parameter_group" "platform" {
  name   = local.database.identifier
  family = "postgres${local.database.engine_version}"
  parameter {
    name         = "max_connections"
    value        = tostring(local.database.max_connections)
    apply_method = "pending-reboot"
  }
  dynamic "parameter" {
    for_each = local.database.slow_statements.parameters
    content {
      name  = parameter.key
      value = parameter.value
    }
  }
}

# The database's own log, made before RDS would make it without a retention.
resource "aws_cloudwatch_log_group" "database" {
  name              = local.database.log_group
  retention_in_days = local.contract.logs.retention_days
}

resource "aws_db_instance" "platform" {
  identifier                  = local.database.identifier
  engine                      = "postgres"
  engine_version              = local.database.engine_version
  instance_class              = local.database.instance_class
  allocated_storage           = local.database.allocated_storage_gb
  max_allocated_storage       = local.database.max_allocated_storage_gb
  storage_type                = "gp3"
  storage_encrypted           = true
  db_name                     = local.database.name
  username                    = local.database.master_username
  manage_master_user_password = true
  db_subnet_group_name        = aws_db_subnet_group.platform.name
  parameter_group_name        = aws_db_parameter_group.platform.name
  vpc_security_group_ids      = [aws_security_group.database.id]
  publicly_accessible         = false
  # A change here is a reviewed PR whose merge is its moment, not the next maintenance window: a
  # new class restarts the database for minutes, so its PR is merged when no run is in progress.
  apply_immediately          = true
  multi_az                   = local.database.multi_az
  availability_zone          = local.database.multi_az ? null : local.contract.network.egress.nat.zone # Single-AZ: the NAT's zone (contract network.egress.runs_zone_reason)
  backup_retention_period    = local.contract.backup.point_in_time.days
  backup_window              = local.contract.backup.daily.window_utc
  maintenance_window         = local.database.maintenance_window_utc # why both: contract database.windows_reason
  copy_tags_to_snapshot      = true
  auto_minor_version_upgrade = true
  # What the database itself shows (contract database.observability_reason): the operating system every
  # monitoring_interval_seconds, and Performance Insights in Database Insights' Standard mode at its free retention.
  monitoring_interval                   = local.database.monitoring_interval_seconds
  monitoring_role_arn                   = aws_iam_role.rds_monitoring.arn
  performance_insights_enabled          = true
  performance_insights_retention_period = local.database.performance_insights_retention_days
  database_insights_mode                = "standard"
  enabled_cloudwatch_logs_exports       = ["postgresql"] # contract database.slow_statements
  deletion_protection                   = true
  skip_final_snapshot                   = false
  final_snapshot_identifier             = "${local.database.identifier}-final"
  depends_on                            = [aws_cloudwatch_log_group.database]
  lifecycle {
    prevent_destroy = true
  }
  tags = { (local.contract.ci.root.keep_tag) = "true" } # contract ci.root.keep_tag_reason
}

# A static parameter (max_connections) takes effect at the instance's next restart (2026-12-04
# note): a change of the group's values reboots the instance in the apply, once RDS says the group waits for it.
resource "terraform_data" "database_reboot" {
  triggers_replace = aws_db_parameter_group.platform.parameter
  provisioner "local-exec" {
    interpreter = ["bash"]
    command     = "${path.module}/reboot-database.sh"
    environment = {
      REGION      = local.contract.region
      DB_INSTANCE = aws_db_instance.platform.identifier
    }
  }
}

# Enhanced Monitoring's role: RDS assumes it to write the instance's operating-system metrics to CloudWatch Logs
# (RDSOSMetrics), with AWS's managed policy for that and nothing else (RDS user guide, Setting up Enhanced Monitoring).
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
      values   = [local.contract.account.id]
    }
  }
}

resource "aws_iam_role" "rds_monitoring" {
  name                 = "${local.contract.database.identifier}-rds-monitoring"
  description          = "RDS Enhanced Monitoring of ${local.database.identifier} (contract database.observability_reason)."
  assume_role_policy   = data.aws_iam_policy_document.rds_monitoring_assume.json
  permissions_boundary = local.workload_boundary
}

resource "aws_iam_role_policy_attachment" "rds_monitoring" {
  role       = aws_iam_role.rds_monitoring.name
  policy_arn = "arn:aws:iam::aws:policy/service-role/AmazonRDSEnhancedMonitoringRole"
}

# The database's own role (database-bootstrap.sql): Dagster and its runs connect as it, never as the
# master user. Its secret has the shape Secrets Manager's RDS rotation reads, so rotation can be turned
# on later. The password is generated at apply time and written write-only: it is never in the state.
# A new password: raise its number in the contract (database.password_versions) and apply. The rollout's bootstrap sets it, then the
# service starts again with it (the service's triggers); a run task reads it when it starts.
resource "aws_secretsmanager_secret" "dagster_database" {
  provider    = aws.shared
  name        = local.database.app_secret
  description = "The Dagster database's own role (not the RDS master user)."
}

ephemeral "aws_secretsmanager_random_password" "dagster_database" {
  password_length     = 40
  exclude_punctuation = true
}

resource "aws_secretsmanager_secret_version" "dagster_database" {
  secret_id = aws_secretsmanager_secret.dagster_database.id
  secret_string_wo = jsonencode({
    engine   = "postgres"
    host     = aws_db_instance.platform.address
    port     = aws_db_instance.platform.port
    dbname   = local.database.name
    username = local.database.app_username
    password = ephemeral.aws_secretsmanager_random_password.dagster_database.random_password
  })
  secret_string_wo_version = local.database.password_versions.dagster_database
}

# What only a person raises (contract alarms.database.load, the catalog's database alarms on the same list): the disk
# at its ceiling, CPU, surplus credits and latency. A full disk stops Dagster and every collector at once.
module "database_load" {
  source   = "../alarm"
  for_each = local.contract.alarms.database.load
  name     = "${local.project}-database-${each.key}"
  broken   = "운영 DB: ${each.value.why}"
  look     = "RDS 의 ${aws_db_instance.platform.identifier} 그래프와 Performance Insights"
  act      = each.value.then
  told     = try(each.value.told, "slack")
  watch = {
    of = {
      namespace = "AWS/RDS", metric = each.value.metric, dimensions = { DBInstanceIdentifier = aws_db_instance.platform.identifier }
      statistic = each.value.statistic, period = each.value.period_seconds
    }
    over    = each.value.operator == "GreaterThanThreshold" ? each.value.threshold : null
    under   = each.value.operator == "LessThanThreshold" ? each.value.threshold : null
    periods = each.value.periods
    missing = each.value.missing
  }
}

# Taken as they are, not made anew: one deploy later these go.
moved {
  from = aws_cloudwatch_metric_alarm.database_load["storage-low"]
  to   = module.database_load["storage-low"].aws_cloudwatch_metric_alarm.this
}

moved {
  from = aws_cloudwatch_metric_alarm.database_load["cpu"]
  to   = module.database_load["cpu"].aws_cloudwatch_metric_alarm.this
}

moved {
  from = aws_cloudwatch_metric_alarm.database_load["cpu-credits-charged"]
  to   = module.database_load["cpu-credits-charged"].aws_cloudwatch_metric_alarm.this
}

moved {
  from = aws_cloudwatch_metric_alarm.database_load["read-latency"]
  to   = module.database_load["read-latency"].aws_cloudwatch_metric_alarm.this
}

moved {
  from = aws_cloudwatch_metric_alarm.database_load["write-latency"]
  to   = module.database_load["write-latency"].aws_cloudwatch_metric_alarm.this
}

moved {
  from = aws_cloudwatch_metric_alarm.database_load["transaction-ids"]
  to   = module.database_load["transaction-ids"].aws_cloudwatch_metric_alarm.this
}

moved {
  from = aws_cloudwatch_metric_alarm.database_load["load"]
  to   = module.database_load["load"].aws_cloudwatch_metric_alarm.this
}

moved {
  from = aws_cloudwatch_metric_alarm.database_load["disk-io-credits"]
  to   = module.database_load["disk-io-credits"].aws_cloudwatch_metric_alarm.this
}

moved {
  from = aws_cloudwatch_metric_alarm.database_load["disk-throughput-credits"]
  to   = module.database_load["disk-throughput-credits"].aws_cloudwatch_metric_alarm.this
}

# Statements past the contract's log_min_duration_statement, counted from the database's log (contract
# database.slow_statements). The log names each one, without its values.
resource "aws_cloudwatch_log_metric_filter" "slow_statements" {
  name           = "${local.project}-database-slow-statements"
  log_group_name = aws_cloudwatch_log_group.database.name
  pattern        = "\"LOG:  duration:\""
  metric_transformation {
    namespace = "${local.project}/database"
    name      = "SlowStatements"
    value     = "1"
    unit      = "Count"
  }
}

module "slow_statements" {
  source = "../alarm"
  name   = "${local.project}-database-slow-statements"
  broken = "운영 DB 에 느린 물음이 ${local.database.slow_statements.alarm.period_seconds / 60}분마다 ${local.database.slow_statements.alarm.count}개 넘게, ${local.database.slow_statements.alarm.periods}번 잇달아"
  look   = "${aws_cloudwatch_log_group.database.name} 의 duration 줄"
  act    = "그 물음을 고침"
  told   = "slack"
  watch = {
    of = {
      namespace = "${local.project}/database", metric = aws_cloudwatch_log_metric_filter.slow_statements.metric_transformation[0].name
      statistic = "Sum", period = local.database.slow_statements.alarm.period_seconds
    }
    at_least = local.database.slow_statements.alarm.count
    periods  = local.database.slow_statements.alarm.periods
    missing  = "notBreaching"
  }
}

# Taken as they are, not made anew: one deploy later these go.
moved {
  from = aws_cloudwatch_metric_alarm.slow_statements
  to   = module.slow_statements.aws_cloudwatch_metric_alarm.this
}

# The run queue's limit is computed from max_connections and the measured connections of the service and of a
# run, and the class from the measured memory (§5): these say when a measurement no longer holds, before a run is
# refused a connection or the database swaps (2026-11-27..12-02 on db.t4g.micro: 61 MiB freeable, 229 MiB
# swapped, and nothing alarmed).
module "database" {
  source = "../alarm"
  for_each = {
    connections = {
      metric = "DatabaseConnections", statistic = "Maximum", under = null
      over   = floor(local.database.max_connections * local.contract.alarms.database.connections_percent / 100)
      broken = "접속이 한도(${local.database.max_connections})의 ${local.contract.alarms.database.connections_percent}% 를 넘음"
      act    = "누가 많이 여는지 보고 그쪽의 접속 수를 줄임"
    }
    memory = {
      metric = "FreeableMemory", statistic = "Minimum", over = null
      under  = local.contract.alarms.database.freeable_memory_floor_mb * 1024 * 1024
      broken = "남은 메모리가 ${local.contract.alarms.database.freeable_memory_floor_mb}MB 아래"
      act    = "느린 물음이 없으면 한 단계 큰 크기로 올림"
    }
  }
  name   = "${local.project}-database-${each.key}"
  broken = "운영 DB: ${each.value.broken}"
  look   = "RDS 의 ${aws_db_instance.platform.identifier} 그래프와 Performance Insights"
  act    = each.value.act
  told   = "morning"
  watch = {
    of = {
      namespace = "AWS/RDS", metric = each.value.metric, dimensions = { DBInstanceIdentifier = aws_db_instance.platform.identifier }
      statistic = each.value.statistic, period = 60
    }
    over    = each.value.over
    under   = each.value.under
    periods = local.contract.alarms.database.window_minutes
    missing = "missing"
  }
}

# Taken as they are, not made anew: one deploy later these go.
moved {
  from = aws_cloudwatch_metric_alarm.database["connections"]
  to   = module.database["connections"].aws_cloudwatch_metric_alarm.this
}

moved {
  from = aws_cloudwatch_metric_alarm.database["memory"]
  to   = module.database["memory"].aws_cloudwatch_metric_alarm.this
}
