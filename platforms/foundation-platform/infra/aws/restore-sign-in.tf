# The monthly restore drill's sign-in (orchestration/foundation_dagster/restore_sign_in.py; coordinator 2026-12-22,
# scale-ledger S32): Zitadel itself starts on the platform instance's restored copy with the live master key and signs a
# token. restore-validation.tf's state machine runs it before its own check, which puts one verdict for both.
#
# The copy holds real members and their waiting mail, so its Zitadel must reach nobody. Its group's only standing way
# out is the copy. Fargate pulls the images and reads the secrets through the task's own network (Amazon ECS developer
# guide, "Fargate task networking"), so the state machine opens HTTPS just before the task, and the task's `close`
# container shuts it and proves it shut before Zitadel starts. The rule is therefore in no state: standing in this
# stack it would be put back by the next apply. No container writes a log, since none could send it by then.

locals {
  restore_sign_in = "${local.project}-restore-sign-in"
  # HTTPS out, as the state machine opens it and restore_sign_in.py close removes it.
  restore_sign_in_way_out = [{ IpProtocol = "tcp", FromPort = 443, ToPort = 443, IpRanges = [{ CidrIp = "0.0.0.0/0" }] }]
  # What must stop answering: the public issuer, AWS's own API and the mail server Zitadel would send through.
  restore_sign_in_ways_out = {
    (local.identity_issuer.host)                 = [443]
    "ec2.${local.contract.region}.amazonaws.com" = [443]
    (local.identity.smtp.host)                   = [443, 465, local.identity.smtp.port]
  }
}

resource "aws_security_group" "restore_sign_in" {
  name        = local.restore_sign_in
  description = "The restore drill sign-in: no inbound; out to the copy alone once it runs"
  vpc_id      = data.aws_vpc.platform.id
}

resource "aws_vpc_security_group_egress_rule" "restore_sign_in_copy" {
  security_group_id            = aws_security_group.restore_sign_in.id
  ip_protocol                  = "tcp"
  from_port                    = 5432
  to_port                      = 5432
  referenced_security_group_id = data.aws_security_group.restore_drill.id
}

resource "aws_vpc_security_group_ingress_rule" "restore_drill_from_sign_in" {
  security_group_id            = data.aws_security_group.restore_drill.id
  ip_protocol                  = "tcp"
  from_port                    = 5432
  to_port                      = 5432
  referenced_security_group_id = aws_security_group.restore_sign_in.id
}

resource "aws_iam_role" "restore_sign_in_execution" {
  name                 = "${local.restore_sign_in}-execution"
  assume_role_policy   = data.aws_iam_policy_document.ecs_tasks_assume.json
  permissions_boundary = local.workload_boundary
}

data "aws_iam_policy_document" "restore_sign_in_execution" {
  statement {
    actions = ["secretsmanager:GetSecretValue"]
    resources = [
      aws_secretsmanager_secret.identity_masterkey.arn,
      data.aws_secretsmanager_secret.identity_database.arn,
      aws_secretsmanager_secret.identity_load_clients.arn,
    ]
  }
}

resource "aws_iam_role_policy" "restore_sign_in_execution" {
  name   = "restore-sign-in-execution"
  role   = aws_iam_role.restore_sign_in_execution.id
  policy = data.aws_iam_policy_document.restore_sign_in_execution.json
}

# The task itself may do one thing: shut its own way out.
resource "aws_iam_role" "restore_sign_in" {
  name                 = local.restore_sign_in
  assume_role_policy   = data.aws_iam_policy_document.ecs_tasks_assume.json
  permissions_boundary = local.workload_boundary
}

data "aws_iam_policy_document" "restore_sign_in" {
  statement {
    actions   = ["ec2:RevokeSecurityGroupEgress"]
    resources = [aws_security_group.restore_sign_in.arn]
  }
}

resource "aws_iam_role_policy" "restore_sign_in" {
  name   = "restore-sign-in"
  role   = aws_iam_role.restore_sign_in.id
  policy = data.aws_iam_policy_document.restore_sign_in.json
}

resource "aws_ecs_task_definition" "restore_sign_in" {
  family                   = local.restore_sign_in
  requires_compatibilities = ["FARGATE"]
  network_mode             = "awsvpc"
  cpu                      = local.identity_service.one_off_size.cpu
  memory                   = local.identity_service.one_off_size.memory
  task_role_arn            = aws_iam_role.restore_sign_in.arn
  execution_role_arn       = aws_iam_role.restore_sign_in_execution.arn
  runtime_platform {
    cpu_architecture        = "ARM64"
    operating_system_family = "LINUX"
  }
  volume {
    name = module.database_trust.volume
  }
  container_definitions = jsonencode([
    module.database_trust.container,
    {
      # Zitadel's image, pulled while there is a way out: the ECS agent pulls a waiting container's image only once its
      # turn comes (amazon-ecs-agent dependencygraph/graph.go, ECS_PULL_DEPENDENT_CONTAINERS_UPFRONT off by default).
      name      = "image"
      image     = local.identity_images["zitadel"]
      essential = false
      command   = ["--version"]
    },
    {
      name       = "close"
      image      = var.dagster_image
      essential  = false
      entryPoint = ["python", "orchestration/foundation_dagster/restore_sign_in.py"]
      command    = ["close"]
      dependsOn  = [{ containerName = "image", condition = "SUCCESS" }, module.database_trust.after]
      environment = [
        { name = "AWS_REGION", value = local.contract.region },
        { name = "SECURITY_GROUP", value = aws_security_group.restore_sign_in.id },
        { name = "WAYS_OUT", value = jsonencode(local.restore_sign_in_ways_out) },
      ]
    },
    {
      name      = "zitadel"
      image     = local.identity_images["zitadel"]
      essential = false
      command   = ["start", "--masterkeyFromEnv", "--tlsMode", "external"]
      dependsOn = [{ containerName = "close", condition = "SUCCESS" }]
      # Its database's host is the copy's, which the state machine names; without it Zitadel has none, never the live one.
      environment = [for each in local.zitadel_environment : each if each.name != "ZITADEL_DATABASE_POSTGRES_HOST"]
      secrets     = local.zitadel_secrets
      mountPoints = [module.database_trust.mount]
    },
    {
      name       = "prove"
      image      = var.dagster_image
      essential  = true
      entryPoint = ["python", "orchestration/foundation_dagster/restore_sign_in.py"]
      command    = ["prove"]
      dependsOn  = [{ containerName = "close", condition = "SUCCESS" }]
      environment = [
        { name = "ISSUER", value = local.identity_issuer.host },
        { name = "ZITADEL_PORT", value = tostring(local.identity_service.zitadel_port) },
      ]
      # The whole secret: ECS writes a key's value that is no string as Go prints it (amazon-ecs-agent agent/asm/asm.go).
      secrets = [{ name = "CLIENTS", valueFrom = aws_secretsmanager_secret.identity_load_clients.arn }]
    },
  ])
}

data "aws_iam_policy_document" "restore_sign_in_launcher" {
  statement {
    actions   = ["ecs:RunTask"]
    resources = ["arn:aws:ecs:${local.contract.region}:${local.contract.account.id}:task-definition/${local.restore_sign_in}:*"]
    condition {
      test     = "ArnEquals"
      variable = "ecs:cluster"
      values   = [aws_ecs_cluster.platform.arn]
    }
  }
  statement {
    actions   = ["iam:PassRole"]
    resources = [aws_iam_role.restore_sign_in.arn, aws_iam_role.restore_sign_in_execution.arn]
    condition {
      test     = "StringEquals"
      variable = "iam:PassedToService"
      values   = ["ecs-tasks.amazonaws.com"]
    }
  }
  statement {
    actions   = ["rds:DescribeDBInstances"]
    resources = ["arn:aws:rds:${local.contract.region}:${local.contract.account.id}:db:*"]
  }
  statement {
    actions   = ["ec2:AuthorizeSecurityGroupEgress"]
    resources = [aws_security_group.restore_sign_in.arn, "arn:aws:ec2:${local.contract.region}:${local.contract.account.id}:security-group-rule/*"]
  }
}

resource "aws_iam_role_policy" "restore_sign_in_launcher" {
  name   = "restore-sign-in-launcher"
  role   = aws_iam_role.restore_validation_launcher.id
  policy = data.aws_iam_policy_document.restore_sign_in_launcher.json
}
