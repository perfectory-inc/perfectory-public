# Right-sizing and scaling the standard way (scale-ledger S06; owner approved 2026-12-11):
# Compute Optimizer recommends a service's task size (contract sizing) and ECS Service Auto Scaling sets how many tasks
# a service runs (contract scaling). Count follows the load, size follows what one copy needs: a service that scales
# on CPU gets only a memory recommendation from Compute Optimizer (its user guide, Requirements for Amazon ECS
# services on Fargate), so the size never grows to absorb traffic the count should take.

# The account's enrollment (Compute Optimizer makes its own service-linked role). Its recommendations: prod-check
# rightsizing.
resource "aws_computeoptimizer_enrollment_status" "account" {
  status = local.contract.sizing.compute_optimizer
}

locals {
  # Every service whose contract entry has a scaling, by the service's name.
  scaled_services = merge(
    { for key, process in local.dagster.services : process.name => process.scaling if can(process.scaling) },
    local.identity_runs ? { (local.identity_service.name) = local.identity_service.scaling } : {},
    { (module.gongzzang.service.name) = local.gongzzang_service.scaling },
    { (module.data_api.service.name) = local.data_api_service.scaling },
    { (module.listing_api.service.name) = local.listing_api_service.scaling },
  )
  # Those whose load fills memory before CPU (contract scaling.reason).
  memory_scaled_services = { for name, scaling in local.scaled_services : name => scaling if can(scaling.memory_target_percent) }
}

# The bounds: Application Auto Scaling keeps the service's desired count between them (the services leave their
# desired count to it, lifecycle ignore_changes).
resource "aws_appautoscaling_target" "service" {
  for_each           = local.scaled_services
  service_namespace  = "ecs"
  scalable_dimension = "ecs:service:DesiredCount"
  resource_id        = "service/${aws_ecs_cluster.platform.name}/${each.key}"
  min_capacity       = each.value.min_tasks
  max_capacity       = each.value.max_tasks
  depends_on         = [aws_ecs_service.dagster, aws_ecs_service.identity, module.gongzzang, module.data_api, module.listing_api]
  # A replaced Dagster service (a new capacity provider, dagster.tf) is registered again.
  lifecycle {
    replace_triggered_by = [terraform_data.service_capacity]
  }
}

# Target tracking on the service's average CPU: Application Auto Scaling makes and owns the alarms that drive it.
resource "aws_appautoscaling_policy" "service_cpu" {
  for_each           = local.scaled_services
  name               = "${each.key}-cpu"
  policy_type        = "TargetTrackingScaling"
  service_namespace  = aws_appautoscaling_target.service[each.key].service_namespace
  scalable_dimension = aws_appautoscaling_target.service[each.key].scalable_dimension
  resource_id        = aws_appautoscaling_target.service[each.key].resource_id
  # Deregistering a target deletes its policies: a new target gets its policy again.
  lifecycle {
    replace_triggered_by = [aws_appautoscaling_target.service[each.key]]
  }
  target_tracking_scaling_policy_configuration {
    target_value       = each.value.cpu_target_percent
    scale_out_cooldown = local.contract.scaling.scale_out_cooldown_seconds
    scale_in_cooldown  = local.contract.scaling.scale_in_cooldown_seconds
    predefined_metric_specification {
      predefined_metric_type = "ECSServiceAverageCPUUtilization"
    }
  }
}

# The same on the service's average memory. With both policies the service takes the larger count of the two.
resource "aws_appautoscaling_policy" "service_memory" {
  for_each           = local.memory_scaled_services
  name               = "${each.key}-memory"
  policy_type        = "TargetTrackingScaling"
  service_namespace  = aws_appautoscaling_target.service[each.key].service_namespace
  scalable_dimension = aws_appautoscaling_target.service[each.key].scalable_dimension
  resource_id        = aws_appautoscaling_target.service[each.key].resource_id
  lifecycle {
    replace_triggered_by = [aws_appautoscaling_target.service[each.key]]
  }
  target_tracking_scaling_policy_configuration {
    target_value       = each.value.memory_target_percent
    scale_out_cooldown = local.contract.scaling.scale_out_cooldown_seconds
    scale_in_cooldown  = local.contract.scaling.scale_in_cooldown_seconds
    predefined_metric_specification {
      predefined_metric_type = "ECSServiceAverageMemoryUtilization"
    }
  }
}

# A leak would keep the added tasks (contract alarms.scaled_out). A task gives one CPU sample a minute, sixty an hour.
module "scaled_out" {
  source   = "../alarm"
  for_each = local.memory_scaled_services
  name     = "${each.key}-scaled-out"
  broken   = "${each.key} 가 ${local.contract.alarms.scaled_out.hours}시간째 ${each.value.min_tasks}대보다 많이 떠 있음"
  look     = "손님이 빠졌을 때 메모리가 돌아오는지"
  act      = "안 돌아오면 새는 것이므로 그 프로그램을 고침"
  told     = "morning"
  watch = {
    of = {
      namespace  = "AWS/ECS", metric = "CPUUtilization"
      dimensions = { ClusterName = aws_ecs_cluster.platform.name, ServiceName = each.key }, statistic = "SampleCount", period = 3600
    }
    over    = 60 * each.value.min_tasks + 30
    periods = local.contract.alarms.scaled_out.hours
    missing = "notBreaching"
  }
}

# Taken as they are, not made anew: one deploy later these go.
moved {
  from = aws_cloudwatch_metric_alarm.scaled_out["perfectory-platform-gongzzang"]
  to   = module.scaled_out["perfectory-platform-gongzzang"].aws_cloudwatch_metric_alarm.this
}
