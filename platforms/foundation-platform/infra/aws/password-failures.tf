# Wrong passwords counted once (coordinator 2026-12-22): the login page took any number of tries until that day, and what
# was tried is in Zitadel's event store alone. A one-off task with its own Zitadel, as the config task
# (identity-config.tf: nothing else in the VPC reaches Zitadel's port); orchestration/foundation_dagster/password_failures.py
# reads and prints counts to the identity log. This file, the module and its test go once it has run.

resource "aws_ecs_task_definition" "password_failures" {
  family                   = "${local.project}-identity-password-failures"
  requires_compatibilities = ["FARGATE"]
  network_mode             = "awsvpc"
  cpu                      = local.identity_service.size.cpu
  memory                   = local.identity_service.size.memory
  execution_role_arn       = aws_iam_role.identity_execution["password_failures"].arn
  runtime_platform {
    operating_system_family = "LINUX"
    cpu_architecture        = "ARM64"
  }
  container_definitions = jsonencode([
    {
      # The service's Zitadel, for this task alone (identity-config.tf).
      name             = "zitadel"
      image            = local.identity_images.zitadel
      essential        = false
      command          = ["start", "--masterkeyFromEnv", "--tlsMode", "external"]
      environment      = local.zitadel_environment
      secrets          = local.zitadel_secrets
      linuxParameters  = { initProcessEnabled = true }
      healthCheck      = merge(local.health_check, { command = ["CMD", "/app/zitadel", "ready"], startPeriod = 60 })
      logConfiguration = local.identity_logs
    },
    {
      # Its end ends the task.
      name      = "password-failures"
      image     = var.dagster_image
      essential = true
      command   = ["python", "orchestration/foundation_dagster/password_failures.py"]
      environment = [
        { name = "ZITADEL_URL", value = "http://localhost:${local.identity_service.zitadel_port}" },
        { name = "ISSUER_HOST", value = local.identity_issuer.host },
        { name = "BREAK_GLASS_USERNAME", value = local.contract.identity.break_glass.username },
      ]
      secrets          = [{ name = "ADMIN_TOKEN", valueFrom = "${aws_secretsmanager_secret.identity_tokens.arn}:admin::" }]
      dependsOn        = [{ containerName = "zitadel", condition = "HEALTHY" }]
      logConfiguration = local.identity_logs
    },
  ])

  lifecycle {
    enabled = local.identity_runs
  }
}

# Once: nothing it names changes with a release.
resource "terraform_data" "password_failures" {
  provisioner "local-exec" {
    interpreter = ["bash"]
    command     = "${path.module}/pre-deploy.sh"
    environment = merge(local.identity_run_environment, {
      TASK_DEFINITION = "${aws_ecs_task_definition.password_failures.family}:${aws_ecs_task_definition.password_failures.revision}"
      SECURITY_GROUP  = aws_security_group.tasks.id
    })
  }
  depends_on = [terraform_data.identity_config, aws_iam_role_policy.identity_execution]

  lifecycle {
    enabled = local.identity_runs
  }
}
