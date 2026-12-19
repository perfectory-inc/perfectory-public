# The catalog's services scale their count the platform's way (infra/aws autoscaling.tf; coordinator 2026-12-19): ECS
# Service Auto Scaling target tracking on average CPU, each between the min_tasks and max_tasks of its contract entry's
# scaling, at the platform contract's one cpu_target_percent and cooldowns (aws-platform.contract.json scaling).

locals {
  scaled_services = {
    (aws_ecs_service.catalog.name) = local.catalog.scaling
    (aws_ecs_service.authz.name)   = local.authz.scaling
  }
}

resource "aws_appautoscaling_target" "service" {
  for_each           = local.scaled_services
  service_namespace  = "ecs"
  scalable_dimension = "ecs:service:DesiredCount"
  resource_id        = "service/${aws_ecs_cluster.lakekeeper.name}/${each.key}"
  min_capacity       = each.value.min_tasks
  max_capacity       = each.value.max_tasks
}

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
    target_value       = lookup(each.value, "cpu_target_percent", local.platform.scaling.cpu_target_percent)
    scale_out_cooldown = local.platform.scaling.scale_out_cooldown_seconds
    scale_in_cooldown  = local.platform.scaling.scale_in_cooldown_seconds
    predefined_metric_specification {
      predefined_metric_type = "ECSServiceAverageCPUUtilization"
    }
  }
}
