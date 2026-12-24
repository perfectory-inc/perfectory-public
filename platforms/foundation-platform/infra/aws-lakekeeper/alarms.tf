# What the catalog's load is measured by and what alarms on it (the contract's alarms). Every signal is AWS's own metric or a metric filter on the logs the tasks
# already write; none is our code.
#
# - Pool saturation: a Lakekeeper pool that waited out its timeout logs sqlx's "pool timed out while waiting for an
#   open connection" (2026-11-27, the write pool of 1), and the database's connections near its max_connections.
# - A refused authorization: Lakekeeper's internal_authorization_error, the 503 every call gets while OpenFGA fails or
#   passes its request deadline, and its own health question to OpenFGA failing.
# - The database's freeable memory near its floor (the shared micro fell to 84 MB in the tests).
#
# The platform's one rule tells the Slack channel of them (infra/aws-base alarm-channel.tf alarm_state), names only.

locals {
  alarms        = local.env.alarms
  log_namespace = "Perfectory/${local.name}"
  log_signals = {
    pool-timeouts = {
      pattern = "\"pool timed out while waiting for an open connection\""
    }
    authorization-errors = {
      # The last two are Lakekeeper's own question to OpenFGA every 10 seconds: told with no caller refused yet.
      pattern = "?\"internal_authorization_error\" ?\"AuthorizationBackendError\" ?\"OpenFGA health check failed\" ?\"Health check timed out\""
    }
    # lakehouse_catalog_reconcile.rs TAKEN_BACK.
    undeclared-grants = {
      pattern = "\"undeclared grants taken back\""
    }
  }
}

resource "aws_cloudwatch_log_metric_filter" "signal" {
  for_each       = local.log_signals
  name           = "${local.name}-${each.key}"
  log_group_name = aws_cloudwatch_log_group.lakekeeper.name
  pattern        = each.value.pattern
  metric_transformation {
    namespace = local.log_namespace
    name      = each.key
    value     = "1"
    unit      = "Count"
  }
}

resource "aws_cloudwatch_metric_alarm" "log_signal" {
  for_each = {
    pool-timeouts        = "a Lakekeeper pool waited out its timeout for a database connection"
    authorization-errors = "Lakekeeper could not reach or use OpenFGA, so calls got 503"
    undeclared-grants    = "the reconciler took back grants of a principal the declaration does not hold: a removed lane's, or one given by hand (the reconciler's log names the principal and each grant)"
  }
  alarm_name          = "${local.name}-${each.key}"
  alarm_description   = "${local.env.title}: ${each.value}."
  namespace           = local.log_namespace
  metric_name         = each.key
  statistic           = "Sum"
  period              = 60
  evaluation_periods  = local.alarms.window_minutes
  datapoints_to_alarm = 1
  threshold           = 1
  comparison_operator = "GreaterThanOrEqualToThreshold"
  # No matching line is no datapoint: nothing is wrong.
  treat_missing_data = "notBreaching"
}

resource "aws_cloudwatch_metric_alarm" "database" {
  for_each = {
    connections = {
      metric    = "DatabaseConnections", statistic = "Maximum", operator = "GreaterThanThreshold"
      threshold = floor(local.own.max_connections * local.alarms.database_connections_percent / 100)
      why       = "the catalog database's connections are above ${local.alarms.database_connections_percent}% of its max_connections (${local.own.max_connections})"
    }
    memory = {
      metric    = "FreeableMemory", statistic = "Minimum", operator = "LessThanThreshold"
      threshold = local.alarms.freeable_memory_floor_mb * 1024 * 1024
      why       = "the catalog database's freeable memory is below ${local.alarms.freeable_memory_floor_mb} MB"
    }
  }
  alarm_name          = "${local.name}-database-${each.key}"
  alarm_description   = "${local.env.title}: ${each.value.why}."
  namespace           = "AWS/RDS"
  metric_name         = each.value.metric
  dimensions          = { DBInstanceIdentifier = aws_db_instance.catalog.identifier }
  statistic           = each.value.statistic
  period              = 60
  evaluation_periods  = local.alarms.window_minutes
  datapoints_to_alarm = local.alarms.window_minutes
  threshold           = each.value.threshold
  comparison_operator = each.value.operator
}

# Slow statements, as the platform's database counts them (platform contract database.slow_statements).
resource "aws_cloudwatch_log_metric_filter" "slow_statements" {
  name           = "${local.name}-database-slow-statements"
  log_group_name = aws_cloudwatch_log_group.database.name
  pattern        = "\"LOG:  duration:\""
  metric_transformation {
    namespace = local.log_namespace
    name      = "slow-statements"
    value     = "1"
    unit      = "Count"
  }
}

resource "aws_cloudwatch_metric_alarm" "slow_statements" {
  alarm_name          = "${local.name}-database-slow-statements"
  alarm_description   = "${local.env.title}: the catalog database had ${local.platform.database.slow_statements.alarm.count} or more slow statements in each of ${local.platform.database.slow_statements.alarm.periods} periods of ${local.platform.database.slow_statements.alarm.period_seconds} s: ${aws_cloudwatch_log_group.database.name} names them."
  namespace           = local.log_namespace
  metric_name         = aws_cloudwatch_log_metric_filter.slow_statements.metric_transformation[0].name
  statistic           = "Sum"
  period              = local.platform.database.slow_statements.alarm.period_seconds
  evaluation_periods  = local.platform.database.slow_statements.alarm.periods
  datapoints_to_alarm = local.platform.database.slow_statements.alarm.periods
  threshold           = local.platform.database.slow_statements.alarm.count
  comparison_operator = "GreaterThanOrEqualToThreshold"
  treat_missing_data  = "notBreaching"
}

# The platform's list of what only a person raises (platform contract alarms.database.load), on the catalog's database.
resource "aws_cloudwatch_metric_alarm" "database_load" {
  for_each            = local.platform.alarms.database.load
  alarm_name          = "${local.name}-database-${each.key}"
  alarm_description   = "${local.env.title}: the catalog database ${each.value.why}: ${each.value.then}."
  namespace           = "AWS/RDS"
  metric_name         = each.value.metric
  dimensions          = { DBInstanceIdentifier = aws_db_instance.catalog.identifier }
  statistic           = startswith(each.value.statistic, "p") ? null : each.value.statistic
  extended_statistic  = startswith(each.value.statistic, "p") ? each.value.statistic : null
  period              = each.value.period_seconds
  evaluation_periods  = each.value.periods
  datapoints_to_alarm = each.value.periods
  threshold           = each.value.threshold
  comparison_operator = each.value.operator
  treat_missing_data  = each.value.missing
}
