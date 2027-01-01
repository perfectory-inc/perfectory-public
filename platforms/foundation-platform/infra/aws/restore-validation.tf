# The restore drill's content check (infra/aws-base backup.tf; orchestration/foundation_dagster/restore_validation.py): AWS Backup
# calls a restore COMPLETED once the instance exists; this logs in to the copy and puts a verdict on the job
# (PutRestoreValidationResult) before the validation window ends and the copy is deleted.
#
# A restore job of the plan that completes (AWS Backup developer guide, "Restore testing validation": the event's
# detail names restoreTestingPlanArn only for a restore test) starts a state machine, which runs the check as one task
# of the Dagster image (it holds psycopg2 and a botocore that has the call) with the event's detail as its one argument.
# A state machine, not a Lambda: a rule reaches a Lambda only through a resource policy on it, and lambda:AddPermission
# is refused the apply role but for CloudFront (infra/aws-ci-root boundaries.tf); Step Functions' runTask.sync is the check
# launcher's pattern (check.tf). A check that ends badly, or a run that fails, tells the alarm topic.

locals {
  restore_validation = "${local.project}-restore-validation"
  catalog_databases  = jsondecode(file("${path.module}/../../config/lakekeeper-prod.contract.json")).databases
  # The databases each drilled instance must hold with their tables: the platform's two, and the catalog's two.
  restore_expected_databases = {
    (local.database.identifier)                   = [local.database.name, local.database.foundation.name]
    (local.catalog_databases.instance.identifier) = [local.catalog_databases.catalog.name, local.catalog_databases.authz.name]
  }
  # The instance and database whose copy also opens the canary member's contact (contract member_api.canary).
  restore_canary = { instance = local.database.identifier, database = local.database.foundation.name }
  # The instance and database whose copy Zitadel's master key must open.
  restore_masterkey = {
    instance = local.database.identifier
    database = local.identity.zitadel.database
    secret   = aws_secretsmanager_secret.identity_masterkey.arn
  }
  # The instance and database whose copy also says how many tables the catalog lists.
  restore_catalog = { instance = local.catalog_databases.instance.identifier, database = local.catalog_databases.catalog.name }
  # A sign-in that could not run still leaves the check to run, which fails the restore for it.
  # The verdict names how each container of the task ended, since they write no log.
  restore_sign_in_not_run = [{
    ErrorEquals = ["States.ALL"]
    Assign      = { signIn = "{% $contains($states.errorOutput.Cause, '\"Containers\"') ? $join($parse($states.errorOutput.Cause).Containers.(Name & ' exit ' & $string(ExitCode)), ', ') : $states.errorOutput.Error %}" }
    Next        = "CheckTheCopy"
  }]
}

# Out: AWS's APIs over TLS (through the NAT) and a drill's copy. Nothing comes in.
resource "aws_security_group" "restore_validation" {
  name        = local.restore_validation
  description = "The restore drill content check: no inbound"
  vpc_id      = data.aws_vpc.platform.id
}

resource "aws_vpc_security_group_egress_rule" "restore_validation_https" {
  security_group_id = aws_security_group.restore_validation.id
  ip_protocol       = "tcp"
  from_port         = 443
  to_port           = 443
  cidr_ipv4         = "0.0.0.0/0"
}

resource "aws_vpc_security_group_egress_rule" "restore_validation_copy" {
  security_group_id            = aws_security_group.restore_validation.id
  ip_protocol                  = "tcp"
  from_port                    = 5432
  to_port                      = 5432
  referenced_security_group_id = data.aws_security_group.restore_drill.id
}

# The copy's one way in: the check, on Postgres' port.
resource "aws_vpc_security_group_ingress_rule" "restore_drill_from_validation" {
  security_group_id            = data.aws_security_group.restore_drill.id
  ip_protocol                  = "tcp"
  from_port                    = 5432
  to_port                      = 5432
  referenced_security_group_id = aws_security_group.restore_validation.id
}

resource "aws_cloudwatch_log_group" "restore_validation" {
  name              = local.contract.backup.log_group
  retention_in_days = local.contract.logs.retention_days
}

resource "aws_iam_role" "restore_validation_execution" {
  name                 = "${local.restore_validation}-execution"
  assume_role_policy   = data.aws_iam_policy_document.ecs_tasks_assume.json
  permissions_boundary = local.workload_boundary
}

data "aws_iam_policy_document" "restore_validation_execution" {
  statement {
    actions   = ["logs:CreateLogStream", "logs:PutLogEvents"]
    resources = ["${aws_cloudwatch_log_group.restore_validation.arn}:log-stream:*"]
  }
}

resource "aws_iam_role_policy" "restore_validation_execution" {
  name   = "restore-validation-execution"
  role   = aws_iam_role.restore_validation_execution.id
  policy = data.aws_iam_policy_document.restore_validation_execution.json
}

# The check reads the copy's endpoint and the source's master secret (RDS names its managed secrets rds!db-...), and
# writes one thing: a restore job's verdict.
resource "aws_iam_role" "restore_validation" {
  name                 = local.restore_validation
  assume_role_policy   = data.aws_iam_policy_document.ecs_tasks_assume.json
  permissions_boundary = local.workload_boundary
}

data "aws_iam_policy_document" "restore_validation" {
  statement {
    sid       = "FindTheCopyAndItsSource"
    actions   = ["rds:DescribeDBInstances"]
    resources = ["arn:aws:rds:${local.contract.region}:${local.contract.account.id}:db:*"]
  }
  statement {
    sid       = "ReadTheSourcesMasterSecret"
    actions   = ["secretsmanager:GetSecretValue"]
    resources = ["arn:aws:secretsmanager:${local.contract.region}:${local.contract.account.id}:secret:rds!db-*"]
  }
  statement {
    sid       = "ReadTheMasterKey"
    actions   = ["secretsmanager:GetSecretValue"]
    resources = [aws_secretsmanager_secret.identity_masterkey.arn]
  }
  statement {
    sid       = "PutTheVerdict"
    actions   = ["backup:PutRestoreValidationResult"]
    resources = ["*"]
  }
}

resource "aws_iam_role_policy" "restore_validation" {
  name   = "restore-validation"
  role   = aws_iam_role.restore_validation.id
  policy = data.aws_iam_policy_document.restore_validation.json
}

# The canary's data key alone (member-keys.tf); the contact key's policy lets this role (contract
# member_api.canary.check_roles) open that key and no other member's.
resource "aws_iam_role_policy" "restore_validation_canary" {
  name   = "member-canary"
  role   = aws_iam_role.restore_validation.id
  policy = data.aws_iam_policy_document.member_canary_read.json
}

resource "aws_ecs_task_definition" "restore_validation" {
  family                   = local.restore_validation
  requires_compatibilities = ["FARGATE"]
  network_mode             = "awsvpc"
  cpu                      = 256
  memory                   = 512
  task_role_arn            = aws_iam_role.restore_validation.arn
  execution_role_arn       = aws_iam_role.restore_validation_execution.arn
  runtime_platform {
    cpu_architecture        = "ARM64"
    operating_system_family = "LINUX"
  }
  volume {
    name = local.server_programs_volume
  }
  container_definitions = jsonencode(concat([for program in local.server_program_containers : merge(program, {
    logConfiguration = local.restore_validation_logs
    }) if program.name == "member-api"], [{
    name       = "restore-validation"
    image      = var.dagster_image
    essential  = true
    entryPoint = ["python", "orchestration/foundation_dagster/restore_validation.py"]
    environment = [
      { name = "AWS_REGION", value = local.contract.region },
      { name = "RESTORE_EXPECTED_DATABASES", value = jsonencode(local.restore_expected_databases) },
      { name = "RESTORE_CANARY", value = jsonencode(local.restore_canary) },
      { name = "RESTORE_MASTERKEY", value = jsonencode(local.restore_masterkey) },
      { name = "RESTORE_CATALOG", value = jsonencode(local.restore_catalog) },
      # foundation-member-api check-canary's keys, as the member task has them (member-api.tf).
      { name = "FOUNDATION_PLATFORM_MEMBER_API_CONTACT_KEY", value = aws_kms_alias.member_contact.arn },
      { name = "FOUNDATION_PLATFORM_MEMBER_API_LOOKUP_KEY", value = aws_kms_alias.member_lookup.arn },
      { name = "FOUNDATION_PLATFORM_MEMBER_API_CONTACT_KEYS", value = local.contact_keys_url },
    ]
    dependsOn        = [{ containerName = "member-api", condition = "SUCCESS" }]
    mountPoints      = [local.server_programs_mount]
    logConfiguration = local.restore_validation_logs
  }]))
}

locals {
  restore_validation_logs = {
    logDriver = "awslogs"
    options = {
      awslogs-group         = aws_cloudwatch_log_group.restore_validation.name
      awslogs-region        = local.contract.region
      awslogs-stream-prefix = "restore-validation"
    }
  }
}

resource "aws_iam_role" "restore_validation_launcher" {
  name                 = "${local.restore_validation}-launcher"
  assume_role_policy   = data.aws_iam_policy_document.states_assume.json
  permissions_boundary = local.workload_boundary
}

data "aws_iam_policy_document" "restore_validation_launcher" {
  statement {
    actions   = ["ecs:RunTask"]
    resources = ["arn:aws:ecs:${local.contract.region}:${local.contract.account.id}:task-definition/${local.restore_validation}:*"]
    condition {
      test     = "ArnEquals"
      variable = "ecs:cluster"
      values   = [aws_ecs_cluster.platform.arn]
    }
  }
  statement {
    actions   = ["ecs:DescribeTasks", "ecs:StopTask"]
    resources = ["arn:aws:ecs:${local.contract.region}:${local.contract.account.id}:task/${aws_ecs_cluster.platform.name}/*"]
  }
  statement {
    actions   = ["iam:PassRole"]
    resources = [aws_iam_role.restore_validation.arn, aws_iam_role.restore_validation_execution.arn]
    condition {
      test     = "StringEquals"
      variable = "iam:PassedToService"
      values   = ["ecs-tasks.amazonaws.com"]
    }
  }
  statement {
    actions   = ["events:DescribeRule", "events:PutRule", "events:PutTargets"]
    resources = ["arn:aws:events:${local.contract.region}:${local.contract.account.id}:rule/StepFunctionsGetEventsForECSTaskRule"]
  }
}

resource "aws_iam_role_policy" "restore_validation_launcher" {
  name   = "restore-validation-launcher"
  role   = aws_iam_role.restore_validation_launcher.id
  policy = data.aws_iam_policy_document.restore_validation_launcher.json
}

resource "aws_sfn_state_machine" "restore_validation" {
  name     = local.restore_validation
  role_arn = aws_iam_role.restore_validation_launcher.arn
  type     = "STANDARD"
  definition = jsonencode({
    Comment       = "Checks a restore drill's copy and puts the verdict on its restore job."
    QueryLanguage = "JSONata"
    StartAt       = "Begin"
    States = {
      Begin = {
        Type   = "Pass"
        Assign = { detail = "{% $states.input.detail %}", signIn = "not run" }
        Next   = "HoldsTheCopyZitadel"
      }
      HoldsTheCopyZitadel = {
        Type    = "Choice"
        Choices = [{ Condition = "{% $detail.sourceResourceArn = '${data.aws_db_instance.platform.db_instance_arn}' %}", Next = "FindTheCopy" }]
        Default = "CheckTheCopy"
      }
      # Before the check: AWS Backup deletes the copy once its verdict is in (developer guide, "Restore testing").
      FindTheCopy = {
        Type      = "Task"
        Resource  = "arn:aws:states:::aws-sdk:rds:describeDBInstances"
        Arguments = { DbInstanceIdentifier = "{% $split($detail.createdResourceArn, ':db:')[1] %}" }
        Assign    = { copyHost = "{% $states.result.DbInstances[0].Endpoint.Address %}" }
        Catch     = local.restore_sign_in_not_run
        Next      = "OpenTheWayOut"
      }
      OpenTheWayOut = {
        Type      = "Task"
        Resource  = "arn:aws:states:::aws-sdk:ec2:authorizeSecurityGroupEgress"
        Arguments = { GroupId = aws_security_group.restore_sign_in.id, IpPermissions = local.restore_sign_in_way_out }
        # Already open, when a task before it never came to shut it: the next one shuts it. Anything else shows there.
        Catch = [{ ErrorEquals = ["States.ALL"], Next = "SignIn" }]
        Next  = "SignIn"
      }
      SignIn = {
        Type     = "Task"
        Resource = "arn:aws:states:::ecs:runTask.sync"
        Arguments = {
          Cluster                  = aws_ecs_cluster.platform.arn
          TaskDefinition           = aws_ecs_task_definition.restore_sign_in.arn
          CapacityProviderStrategy = [{ CapacityProvider = "FARGATE", Weight = 1 }]
          NetworkConfiguration = {
            AwsvpcConfiguration = {
              Subnets        = local.egress_subnets
              SecurityGroups = [aws_security_group.restore_sign_in.id]
              AssignPublicIp = "DISABLED"
            }
          }
          Overrides = {
            ContainerOverrides = [
              { Name = "close", Environment = [{ Name = "COPY_HOST", Value = "{% $copyHost %}" }] },
              { Name = "zitadel", Environment = [{ Name = "ZITADEL_DATABASE_POSTGRES_HOST", Value = "{% $copyHost %}" }] },
            ]
          }
        }
        TimeoutSeconds = 1500
        Assign         = { signIn = "{% 'exit ' & $string($states.result.Containers[Name='prove'].ExitCode) %}" }
        Catch          = local.restore_sign_in_not_run
        Next           = "CheckTheCopy"
      }
      CheckTheCopy = {
        Type     = "Task"
        Resource = "arn:aws:states:::ecs:runTask.sync"
        Arguments = {
          Cluster                  = aws_ecs_cluster.platform.arn
          TaskDefinition           = aws_ecs_task_definition.restore_validation.arn
          CapacityProviderStrategy = [for each in local.contract.ecs.run_capacity_provider_strategy : { CapacityProvider = each.capacityProvider, Weight = each.weight }]
          NetworkConfiguration = {
            AwsvpcConfiguration = {
              Subnets        = local.egress_subnets
              SecurityGroups = [aws_security_group.restore_validation.id]
              AssignPublicIp = "DISABLED"
            }
          }
          Overrides = {
            ContainerOverrides = [{
              Name    = "restore-validation"
              Command = "{% [$string($merge([$detail, {'signIn': $signIn}]))] %}"
            }]
          }
        }
        # The copy lives the validation window; the check is minutes.
        TimeoutSeconds = local.contract.backup.restore_test.validation_window_hours * 3600
        End            = true
      }
    }
  })
  depends_on = [aws_iam_role_policy.restore_validation_launcher, aws_iam_role_policy.restore_sign_in_launcher]
}

resource "aws_cloudwatch_event_rule" "restore_completed" {
  name        = "${local.project}-restore-test-completed"
  description = "A restore test of the monthly drill completed: check its copy."
  event_pattern = jsonencode({
    source        = ["aws.backup"]
    "detail-type" = ["Restore Job State Change"]
    detail = {
      status = ["COMPLETED"]
      # By the plan's name: AWS ends its ARN with an id of its own.
      restoreTestingPlanArn = [{ wildcard = "arn:aws:backup:${local.contract.region}:${local.contract.account.id}:restore-testing-plan:${local.contract.backup.restore_test.plan}-*" }]
    }
  })
}

data "aws_iam_policy_document" "events_assume" {
  statement {
    actions = ["sts:AssumeRole"]
    principals {
      type        = "Service"
      identifiers = ["events.amazonaws.com"]
    }
    condition {
      test     = "StringEquals"
      variable = "aws:SourceAccount"
      values   = [local.contract.account.id]
    }
  }
}

resource "aws_iam_role" "restore_validation_start" {
  name                 = "${local.restore_validation}-start"
  assume_role_policy   = data.aws_iam_policy_document.events_assume.json
  permissions_boundary = local.workload_boundary
}

data "aws_iam_policy_document" "restore_validation_start" {
  statement {
    actions   = ["states:StartExecution"]
    resources = [aws_sfn_state_machine.restore_validation.arn]
  }
}

resource "aws_iam_role_policy" "restore_validation_start" {
  name   = "restore-validation-start"
  role   = aws_iam_role.restore_validation_start.id
  policy = data.aws_iam_policy_document.restore_validation_start.json
}

resource "aws_cloudwatch_event_target" "restore_completed" {
  rule     = aws_cloudwatch_event_rule.restore_completed.name
  arn      = aws_sfn_state_machine.restore_validation.arn
  role_arn = aws_iam_role.restore_validation_start.arn
}

# A check that found the copy wanting, or could not run, ends its execution failed: the alarm topic hears it, as a
# backup job's failure (infra/aws-base backup.tf).
resource "aws_cloudwatch_event_rule" "restore_validation_failed" {
  name        = "${local.restore_validation}-failed"
  description = "The restore drill's content check failed."
  event_pattern = jsonencode({
    source        = ["aws.states"]
    "detail-type" = ["Step Functions Execution Status Change"]
    detail = {
      stateMachineArn = [aws_sfn_state_machine.restore_validation.arn]
      status          = ["FAILED", "TIMED_OUT", "ABORTED"]
    }
  })
}

resource "aws_cloudwatch_event_target" "restore_validation_failed" {
  rule     = aws_cloudwatch_event_rule.restore_validation_failed.name
  arn      = data.aws_sns_topic.alarms.arn
  role_arn = data.aws_iam_role.alarm_ok.arn
  input_transformer {
    input_paths    = { status = "$.detail.status", time = "$.time" }
    input_template = <<-EOT
      {"version": "1.0", "source": "custom", "content": {"textType": "client-markdown", "title": "Restore check failed", "description": "The restore drill's content check ended <status> at <time>. AWS Backup console, Jobs, Restore jobs: its validation message; log group /${local.project}/restore-validation."}}
    EOT
  }
}
