# Right-sizing and scaling the standard way (W136, owner approved 2026-12-11; root ADR-0574's 2026-12-11 addendum):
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
    { (local.listing_api_service.name) = local.listing_api_service.scaling },
  )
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
  depends_on         = [aws_ecs_service.dagster, aws_ecs_service.identity, aws_ecs_service.listing_api]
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
    # The contract's one target; an entry overrides it only with its own measured reason (contract scaling).
    target_value       = lookup(each.value, "cpu_target_percent", local.contract.scaling.cpu_target_percent)
    scale_out_cooldown = local.contract.scaling.scale_out_cooldown_seconds
    scale_in_cooldown  = local.contract.scaling.scale_in_cooldown_seconds
    predefined_metric_specification {
      predefined_metric_type = "ECSServiceAverageCPUUtilization"
    }
  }
}
