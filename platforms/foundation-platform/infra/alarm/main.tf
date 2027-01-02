# One alarm, and the one way a stack makes one: who cannot do what, where to look and what to do stand in its description,
# which the message in Slack says whole (../aws-base alarm-channel.tf) and the morning message in part
# (orchestration/foundation_dagster/morning.py). One that only the morning tells says so there too, so no list names it.

variable "name" {
  type = string
}

# EventBridge puts the description between the quotes of a JSON text as it is.
variable "broken" {
  description = "Who cannot do what, or what is about to be lost."
  type        = string
  validation {
    condition     = can(regex("^[^\"\\\\<>\\n]+[^\"\\\\<>\\n.]$", var.broken))
    error_message = "One line with no quotation mark, backslash or angle bracket, and no full stop at its end."
  }
}

variable "look" {
  description = "Where to look."
  type        = string
  validation {
    condition     = can(regex("^[^\"\\\\<>\\n]+[^\"\\\\<>\\n.]$", var.look))
    error_message = "One line with no quotation mark, backslash or angle bracket, and no full stop at its end."
  }
}

variable "act" {
  description = "What to do."
  type        = string
  validation {
    condition     = can(regex("^[^\"\\\\<>\\n]+[^\"\\\\<>\\n.]$", var.act))
    error_message = "One line with no quotation mark, backslash or angle bracket, and no full stop at its end."
  }
}

variable "told" {
  description = "slack: a promise is being broken, or what cannot be taken back is near. morning: it can wait for the weekday's message."
  type        = string
  validation {
    condition     = contains(["slack", "morning"], var.told)
    error_message = "slack or morning."
  }
}

variable "watch" {
  description = "One metric (of), or several and what is made of them (queries; the one named value is judged), its limit (one of over, at_least and under) and for how many periods running. missing: what a period without a number is."
  type = object({
    of = optional(object({
      namespace  = string
      metric     = string
      dimensions = optional(map(string))
      statistic  = string
      period     = number
    }))
    queries = optional(map(object({
      expression = optional(string)
      period     = optional(number)
      of = optional(object({
        namespace  = string
        metric     = string
        dimensions = optional(map(string))
        statistic  = string
        period     = number
      }))
    })), {})
    over        = optional(number)
    at_least    = optional(number)
    under       = optional(number)
    periods     = number
    missing     = string
    few_samples = optional(string)
  })
  validation {
    condition     = length([for limit in [var.watch.over, var.watch.at_least, var.watch.under] : limit if limit != null]) == 1
    error_message = "One limit: over, at_least or under."
  }
  validation {
    condition     = (var.watch.of == null) == contains(keys(var.watch.queries), "value")
    error_message = "One metric (of), or queries with one named value."
  }
}

locals {
  mark       = jsondecode(file("${path.module}/../../config/promises.contract.json")).told.mark
  percentile = try(startswith(var.watch.of.statistic, "p"), false)
}

resource "aws_cloudwatch_metric_alarm" "this" {
  alarm_name          = var.name
  alarm_description   = "${var.told == "morning" ? local.mark : ""}${var.broken}. 볼 곳: ${var.look}. 할 일: ${var.act}."
  namespace           = try(var.watch.of.namespace, null)
  metric_name         = try(var.watch.of.metric, null)
  dimensions          = try(var.watch.of.dimensions, null)
  statistic           = local.percentile ? null : try(var.watch.of.statistic, null)
  extended_statistic  = local.percentile ? var.watch.of.statistic : null
  period              = try(var.watch.of.period, null)
  evaluation_periods  = var.watch.periods
  datapoints_to_alarm = var.watch.periods
  threshold           = coalesce(var.watch.over, var.watch.at_least, var.watch.under)
  comparison_operator = (
    var.watch.over != null ? "GreaterThanThreshold" : var.watch.at_least != null ? "GreaterThanOrEqualToThreshold" : "LessThanThreshold"
  )
  treat_missing_data                    = var.watch.missing
  evaluate_low_sample_count_percentiles = var.watch.few_samples
  dynamic "metric_query" {
    for_each = var.watch.queries
    content {
      id          = metric_query.key
      expression  = metric_query.value.expression
      period      = metric_query.value.period
      return_data = metric_query.key == "value"
      dynamic "metric" {
        for_each = metric_query.value.of[*]
        content {
          namespace   = metric.value.namespace
          metric_name = metric.value.metric
          dimensions  = metric.value.dimensions
          stat        = metric.value.statistic
          period      = metric.value.period
        }
      }
    }
  }
}

output "alarm" {
  value = aws_cloudwatch_metric_alarm.this
}
