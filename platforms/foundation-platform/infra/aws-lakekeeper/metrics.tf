# How long the catalog and OpenFGA take and how often the catalog fails (contract alarms.requests). Both expose
# Prometheus metrics and CloudWatch reads none, so AWS's OpenTelemetry collector runs beside the catalog and writes them
# to its own log in CloudWatch's embedded metric format (collector.yaml): no key, no other service. The catalog does not
# need it: it is not essential, it starts again by itself, and its memory is capped inside the task's 512 MB, of which
# Lakekeeper used about 18.

locals {
  # The version contract's pin, as compose files spell it; the task runs it by the index digest.
  collector_image = replace("public.ecr.aws/aws-observability/aws-otel-collector:v0.52.0@sha256:3e59ab30359e7593c4d43e990284a18641b0ffdc6eda557142014e3739c66923", "/:[^:/@]+@/", "@")
  collector = {
    name      = "metrics"
    image     = local.collector_image
    essential = false
    memory    = 256
    environment = [
      { name = "AOT_CONFIG_CONTENT", value = file("${path.module}/collector.yaml") },
      { name = "AUTHZ_HOST", value = "authz.${aws_service_discovery_private_dns_namespace.lakekeeper.name}" },
      { name = "AWS_REGION", value = local.region },
      { name = "NAMESPACE", value = local.log_namespace },
      # Go frees memory before the cap would stop it.
      { name = "GOMEMLIMIT", value = "200MiB" },
    ]
    restartPolicy    = local.restart_policy
    logConfiguration = local.logs["metrics"]
  }
  request_alarms = {
    slow = {
      metric = "CatalogRequestSeconds", statistic = "Average", threshold = local.alarms.requests.slow_seconds
      why    = "took more than ${local.alarms.requests.slow_seconds} s a request on average"
    }
    faults = {
      metric = "CatalogServerFaults", statistic = "Sum", threshold = local.alarms.requests.faults
      why    = "answered ${local.alarms.requests.faults} or more requests with a server fault"
    }
  }
}

resource "aws_vpc_security_group_ingress_rule" "authz_metrics_from_catalog" {
  security_group_id            = aws_security_group.authz.id
  ip_protocol                  = "tcp"
  from_port                    = 2112
  to_port                      = 2112
  referenced_security_group_id = aws_security_group.catalog.id
}

resource "aws_cloudwatch_metric_alarm" "requests" {
  for_each            = local.request_alarms
  alarm_name          = "${local.name}-requests-${each.key}"
  alarm_description   = "${local.env.title}: the catalog ${each.value.why} in each of ${local.alarms.requests.periods} periods of ${local.alarms.requests.period_seconds} s."
  namespace           = local.log_namespace
  metric_name         = each.value.metric
  statistic           = each.value.statistic
  period              = local.alarms.requests.period_seconds
  evaluation_periods  = local.alarms.requests.periods
  datapoints_to_alarm = local.alarms.requests.periods
  threshold           = each.value.threshold
  comparison_operator = "GreaterThanOrEqualToThreshold"
  treat_missing_data  = "notBreaching"
}
