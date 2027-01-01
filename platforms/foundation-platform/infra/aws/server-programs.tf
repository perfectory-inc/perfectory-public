# The servers' own commands in a task that is not theirs (contract dagster.server_programs): the erasure and the daily standing
# run them for their database roles' sake, and the restore check opens the canary with one. Each program comes from its
# server's image, by the digest the service runs: the task's first containers copy them to a volume, and the run starts once
# they ended well (ECS dependsOn SUCCESS). A change to a server so builds that server alone.

locals {
  server_programs_volume = "server-programs"
  server_programs_mount  = { sourceVolume = local.server_programs_volume, containerPath = local.dagster.server_programs.directory, readOnly = true }
  # The task's first containers; each adds its log.
  server_program_containers = [for name in local.dagster.server_programs.programs : {
    name      = name
    image     = var.service_images[name]
    essential = false
    # The volume is root's; the run reads and starts what lies in it.
    user        = "0"
    entryPoint  = ["/bin/cp"]
    command     = ["/usr/local/bin/foundation-${name}", "${local.dagster.server_programs.directory}/"]
    mountPoints = [merge(local.server_programs_mount, { readOnly = false })]
  }]
  server_program_run_logs = {
    logDriver = "awslogs"
    options = {
      awslogs-group         = aws_cloudwatch_log_group.dagster.name
      awslogs-region        = local.contract.region
      awslogs-stream-prefix = local.dagster.server_programs.family
    }
  }
}

# The run task Dagster's launcher would register (orchestration/deploy/dagster.yaml run_launcher), with those containers before
# the run's. The launcher overrides the command, the size and the role of the container it knows as `run`.
resource "aws_ecs_task_definition" "server_programs" {
  family                   = local.dagster.server_programs.family
  requires_compatibilities = ["FARGATE"]
  network_mode             = "awsvpc"
  cpu                      = 256
  memory                   = 512
  execution_role_arn       = aws_iam_role.run_execution.arn
  task_role_arn            = aws_iam_role.run_default.arn
  runtime_platform {
    cpu_architecture        = "ARM64"
    operating_system_family = "LINUX"
  }
  volume {
    name = local.server_programs_volume
  }
  container_definitions = jsonencode(concat([for program in local.server_program_containers : merge(program, {
    logConfiguration = local.server_program_run_logs
    })], [{
    name             = "run"
    image            = var.dagster_image
    essential        = true
    environment      = local.dagster_database_environment
    secrets          = local.dagster_secrets
    dependsOn        = [for program in local.server_program_containers : { containerName = program.name, condition = "SUCCESS" }]
    mountPoints      = [local.server_programs_mount]
    logConfiguration = local.server_program_run_logs
  }]))
}
