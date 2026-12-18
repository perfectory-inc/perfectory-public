# The edge probe from outside Cloudflare (root ADR-0327; contract edge_probe, coordinator 2026-12-18): an EventBridge
# Scheduler schedule starts a Lambda that reads every by-PNU Worker on its production hostname as a user does
# (edge-probe/handler.py around the unchanged scripts/ops/by-pnu-edge-probe.py), with each lane's newest gate sample
# read through the credential vendor's by-pnu-smoke alias (collect.tf, read-only on control/by-pnu-gate-sample/), and
# one tile of each current map release on the tile gateway's public host (the tile lane), and, while the data API is on
# (contract data_api.service.desired_count above 0), its 시도 list through the API edge (the data API lane).
# It puts one metric a lane and the lanes it probed; the alarms below judge each change and tell the alarm topic,
# which Chatbot carries to Slack (the OK through the account's one OK rule, contract alarms.ok_reason). No key or webhook is stored, and nothing remembers a verdict but CloudWatch.
locals {
  edge_probe = local.contract.edge_probe
  # The lanes the probe reads: every by-PNU Worker the Workers deploy lists, as the probe script reads them.
  edge_probe_lanes = toset(concat([for worker in jsondecode(file("${path.module}/../../config/worker-deploys.contract.json")).workers :
  worker.smoke.lane if worker.smoke.kind == "by-pnu"], [local.edge_probe_tile_lane], keys(local.edge_probe_data_api)))
  edge_probe_tile_lane = "tiles"
  # At 0 tasks the data API answers nothing by design: no lane, no alarm, no variables.
  edge_probe_data_api = local.contract.data_api.service.desired_count > 0 ? { "data-api" = "https://${local.contract.api_edge.hostname}" } : {}
  edge_probe_name      = "${local.project}-edge-probe"
}

data "archive_file" "edge_probe" {
  type        = "zip"
  output_path = "${path.module}/.build/edge-probe.zip"
  source {
    filename = "handler.py"
    content  = file("${path.module}/edge-probe/handler.py")
  }
  # The probe and what it reads, at the paths it reads them from (its PLATFORM is the package's root).
  dynamic "source" {
    for_each = toset(["scripts/ops/by-pnu-edge-probe.py", "config/r2-connections.contract.json", "config/worker-deploys.contract.json",
    "datasets/sources/data-go-kr-onbid/data-go-kr-onbid.contract.json", "config/load-test.contract.json", "config/cdn-front-door.contract.json"])
    content {
      filename = source.key
      content  = file("${path.module}/../../${source.key}")
    }
  }
}

resource "aws_iam_role" "edge_probe" {
  name                 = local.edge_probe_name
  assume_role_policy   = data.aws_iam_policy_document.lambda_assume.json
  permissions_boundary = local.workload_boundary
}

resource "aws_cloudwatch_log_group" "edge_probe" {
  name              = "/aws/lambda/${local.edge_probe_name}"
  retention_in_days = local.contract.ecs.log_retention_days
}

data "aws_iam_policy_document" "edge_probe" {
  statement {
    actions   = ["lambda:InvokeFunction"]
    resources = [aws_lambda_alias.by_pnu_smoke.arn]
  }
  statement {
    actions   = ["cloudwatch:PutMetricData"]
    resources = ["*"]
    condition {
      test     = "StringEquals"
      variable = "cloudwatch:namespace"
      values   = [local.edge_probe.namespace]
    }
  }
  statement {
    actions   = ["logs:CreateLogStream", "logs:PutLogEvents"]
    resources = ["${aws_cloudwatch_log_group.edge_probe.arn}:*"]
  }
}

resource "aws_iam_role_policy" "edge_probe" {
  name   = "probe"
  role   = aws_iam_role.edge_probe.id
  policy = data.aws_iam_policy_document.edge_probe.json
}

resource "aws_lambda_function" "edge_probe" {
  function_name    = local.edge_probe_name
  description      = "Reads every by-PNU Worker and the current map tiles on their production hostnames as a user does (root ADR-0327)."
  role             = aws_iam_role.edge_probe.arn
  runtime          = "python3.14"
  architectures    = ["arm64"]
  handler          = "handler.handler"
  filename         = data.archive_file.edge_probe.output_path
  source_code_hash = data.archive_file.edge_probe.output_base64sha256
  timeout          = local.edge_probe.timeout_seconds
  memory_size      = local.edge_probe.memory_mb
  environment {
    variables = merge({
      VEND_FUNCTION    = "${aws_lambda_function.r2_vend.function_name}:${aws_lambda_alias.by_pnu_smoke.name}"
      METRIC_NAMESPACE = local.edge_probe.namespace
      TILE_LANE        = local.edge_probe_tile_lane
    }, [for lane, url in local.edge_probe_data_api : { DATA_API_LANE = lane, DATA_API_URL = url }]...)
  }
  logging_config {
    log_format = "Text"
    log_group  = aws_cloudwatch_log_group.edge_probe.name
  }
  depends_on = [aws_iam_role_policy.edge_probe]
}

# EventBridge Scheduler, not a rule: a rule reaches a Lambda only through a resource policy on it, and lambda:AddPermission
# is a sharing call the apply role is refused (contract ci.sharing). The schedule invokes it as a role of its own.
data "aws_iam_policy_document" "scheduler_assume" {
  statement {
    actions = ["sts:AssumeRole"]
    principals {
      type        = "Service"
      identifiers = ["scheduler.amazonaws.com"]
    }
    condition {
      test     = "StringEquals"
      variable = "aws:SourceAccount"
      values   = [local.contract.account.id]
    }
  }
}

resource "aws_iam_role" "edge_probe_schedule" {
  name                 = "${local.edge_probe_name}-schedule"
  assume_role_policy   = data.aws_iam_policy_document.scheduler_assume.json
  permissions_boundary = local.workload_boundary
}

data "aws_iam_policy_document" "edge_probe_schedule" {
  statement {
    actions   = ["lambda:InvokeFunction"]
    resources = [aws_lambda_function.edge_probe.arn]
  }
}

resource "aws_iam_role_policy" "edge_probe_schedule" {
  name   = "invoke"
  role   = aws_iam_role.edge_probe_schedule.id
  policy = data.aws_iam_policy_document.edge_probe_schedule.json
}

# No retry: the next quarter-hour is the retry, and a missed one shows on the heartbeat alarm.
resource "aws_scheduler_schedule" "edge_probe" {
  name                = local.edge_probe_name
  description         = "The quarter-hourly edge probe (root ADR-0327)."
  schedule_expression = local.edge_probe.schedule
  flexible_time_window {
    mode = "OFF"
  }
  target {
    arn      = aws_lambda_function.edge_probe.arn
    role_arn = aws_iam_role.edge_probe_schedule.arn
    retry_policy {
      maximum_retry_attempts = 0
    }
  }
  depends_on = [aws_iam_role_policy.edge_probe_schedule]
}

# A lane that failed its reads. No data (a by-PNU lane not cut over, or the probe not run) leaves it as it was: the
# heartbeat below says when the probe itself stopped.
resource "aws_cloudwatch_metric_alarm" "edge_probe_lane" {
  for_each            = local.edge_probe_lanes
  alarm_name          = "${local.edge_probe_name}-${each.key}"
  alarm_description   = "The edge lane ${each.key} failed the edge probe (root ADR-0327): it is not served as a user reads it. Log group ${aws_cloudwatch_log_group.edge_probe.name}."
  namespace           = local.edge_probe.namespace
  metric_name         = "LaneFailed"
  dimensions          = { Lane = each.key }
  statistic           = "Maximum"
  period              = local.edge_probe.period_seconds
  evaluation_periods  = 1
  threshold           = 1
  comparison_operator = "GreaterThanOrEqualToThreshold"
  treat_missing_data  = "ignore"
  alarm_actions       = [aws_sns_topic.alarms.arn]
}

# The probe ran in each of the last heartbeat_periods periods (the tile lane is read on every run); a run that failed
# puts nothing.
resource "aws_cloudwatch_metric_alarm" "edge_probe_silent" {
  alarm_name          = "${local.edge_probe_name}-silent"
  alarm_description   = "The edge probe read no lane for ${local.edge_probe.heartbeat_periods} runs: it fails or does not run. Log group ${aws_cloudwatch_log_group.edge_probe.name}."
  namespace           = local.edge_probe.namespace
  metric_name         = "LanesProbed"
  statistic           = "Maximum"
  period              = local.edge_probe.period_seconds
  evaluation_periods  = local.edge_probe.heartbeat_periods
  threshold           = 1
  comparison_operator = "LessThanThreshold"
  treat_missing_data  = "breaching"
  alarm_actions       = [aws_sns_topic.alarms.arn]
}
