# Staff sign in with a passkey, not a password (contract identity.staff_passkeys; the rules are in the code location's
# orchestration/foundation_dagster/staff_passkeys.py). A new value of the contract's `run` runs it once, in a one-off task
# with its own Zitadel, as the config task (identity-config.tf: nothing else in the VPC reaches Zitadel's port). A new
# value of `count_failures` runs the same task once to count wrong passwords, which changes nothing.

locals {
  staff_passkeys_run = local.identity_runs && local.contract.identity.staff_passkeys.run != null
}

resource "aws_ecs_task_definition" "staff_passkeys" {
  family                   = "${local.project}-identity-staff-passkeys"
  requires_compatibilities = ["FARGATE"]
  network_mode             = "awsvpc"
  cpu                      = local.identity_service.size.cpu
  memory                   = local.identity_service.size.memory
  execution_role_arn       = aws_iam_role.identity_execution["staff_passkeys"].arn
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
      name      = "staff-passkeys"
      image     = var.dagster_image
      essential = true
      command   = ["python", "orchestration/foundation_dagster/staff_passkeys.py", "run"]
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

resource "terraform_data" "staff_password_failures" {
  triggers_replace = { count = local.contract.identity.staff_passkeys.count_failures }
  provisioner "local-exec" {
    interpreter = ["bash"]
    command     = "${path.module}/pre-deploy.sh"
    environment = merge(local.identity_run_environment, {
      TASK_DEFINITION = "${aws_ecs_task_definition.staff_passkeys.family}:${aws_ecs_task_definition.staff_passkeys.revision}"
      SECURITY_GROUP  = aws_security_group.tasks.id
      OVERRIDES       = jsonencode({ containerOverrides = [{ name = "staff-passkeys", command = ["python", "orchestration/foundation_dagster/staff_passkeys.py", "count-failures"] }] })
    })
  }
  depends_on = [terraform_data.identity_config, aws_iam_role_policy.identity_execution]

  lifecycle {
    enabled = local.identity_runs
  }
}

resource "terraform_data" "staff_passkeys" {
  triggers_replace = { run = local.contract.identity.staff_passkeys.run }
  provisioner "local-exec" {
    interpreter = ["bash"]
    command     = "${path.module}/pre-deploy.sh"
    # Its own Zitadel may send the links' mail, so it runs with the mail group too.
    environment = merge(local.identity_run_environment, {
      TASK_DEFINITION = "${aws_ecs_task_definition.staff_passkeys.family}:${aws_ecs_task_definition.staff_passkeys.revision}"
      SECURITY_GROUP  = join(",", [aws_security_group.tasks.id, aws_security_group.identity_mail.id])
    })
  }
  # The login page serves the links and the configuration closes the password reset first.
  depends_on = [terraform_data.identity_config, terraform_data.identity_sign_in_proof, aws_iam_role_policy.identity_execution]

  lifecycle {
    enabled = local.staff_passkeys_run
  }
}
