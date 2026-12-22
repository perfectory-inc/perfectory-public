# The old Gongzzang members' import (one-off: 옛 공짱 회원 이전 완료; contract member_import,
# config/gongzzang-member-import.contract.json): the task the lane gongzzang_member_import's run hands its restored copy
# to, after the erasure run's Zitadel task (privacy.tf).
#
# The run writes the copy's address to source_secret, starts the state machine launcher with no input, and empties the
# secret when the machine ends; the machine starts the task with its command fixed (RunTask's caller could override the
# command or the role). The task runs its own Zitadel (nothing else in the VPC reaches Zitadel's port) beside the member
# API's import-gongzzang, which makes each member's user as the import's machine user (ORG_USER_MANAGER of the members'
# organization alone, infra/identity-zitadel), writes the store as the import's database role, seals with the member
# keys as its task role, and records a leaving in the erasure ledger. Everything here goes after the final run.

locals {
  member_import_launcher = "arn:aws:states:${local.contract.region}:${local.contract.account.id}:stateMachine:${local.contract.member_import.launcher}"
  member_import_task     = "arn:aws:ecs:${local.contract.region}:${local.contract.account.id}:task-definition/${local.contract.member_import.family}"
  # The old service's document files (the import contract's documents.url), in the old account.
  member_import_documents = jsondecode(file("${path.module}/../../config/gongzzang-member-import.contract.json")).documents.url
}

# The copy's address, which the run writes before it starts the machine and empties after: never an override, a log
# line or a state machine's input.
resource "aws_secretsmanager_secret" "member_import_source" {
  name        = local.contract.member_import.source_secret
  description = "The restored old Gongzzang copy's address for the member import task, written by the import lane's run."
}

# The import machine user's token and its organization, which the identity config task writes (identity-config.tf).
resource "aws_secretsmanager_secret" "identity_member_import" {
  name        = local.identity.secrets.member_import
  description = "The member import's Zitadel machine user's token (its organization's user manager), written by the identity config task."
}

data "aws_iam_policy_document" "identity_member_import" {
  statement {
    sid       = "OnlyTheImportTaskReads"
    effect    = "Deny"
    actions   = ["secretsmanager:GetSecretValue"]
    resources = ["*"]
    principals {
      type        = "*"
      identifiers = ["*"]
    }
    condition {
      test     = "ArnNotEquals"
      variable = "aws:PrincipalArn"
      values   = ["arn:aws:iam::${local.contract.account.id}:role/${local.project}-identity-member_import-execution"]
    }
  }
}

resource "aws_secretsmanager_secret_policy" "identity_member_import" {
  secret_arn          = aws_secretsmanager_secret.identity_member_import.arn
  policy              = data.aws_iam_policy_document.identity_member_import.json
  block_public_policy = true
}

# The task's own role: it seals and opens contacts and makes a phone's and a CI's HMAC (each key's policy grants it,
# member-api.tf), and creates a leaving's request in the erasure ledger, as the member task does.
resource "aws_iam_role" "member_import" {
  name                 = local.contract.member_import.task_role
  assume_role_policy   = data.aws_iam_policy_document.ecs_tasks_assume.json
  permissions_boundary = local.workload_boundary
}

data "aws_iam_policy_document" "member_import" {
  # The old members' document photos, which the old account's bucket policy lets this role alone read until the final
  # run (the import contract's documents); the task keeps each beside its member's key (member-keys.tf).
  statement {
    sid       = "ReadTheOldDocuments"
    actions   = ["s3:GetObject"]
    resources = ["${replace(local.member_import_documents, "s3://", "arn:aws:s3:::")}*"]
  }
  # Each certificate it keeps is read once, as an upload is (certificate::read_imported; owner 2026-12-21).
  statement {
    sid       = "ReadACertificate"
    actions   = ["textract:DetectDocumentText"]
    resources = ["*"]
  }
  statement {
    sid       = "RecordALeaving"
    actions   = ["s3:PutObject"]
    resources = ["${aws_s3_bucket.audit.arn}/${local.erasure_ledger.requests_prefix}*"]
    condition {
      test     = "StringEquals"
      variable = "s3:if-none-match"
      values   = ["*"]
    }
  }
}

resource "aws_iam_role_policy" "member_import" {
  name   = "member-import"
  role   = aws_iam_role.member_import.id
  policy = data.aws_iam_policy_document.member_import.json
}

resource "aws_ecs_task_definition" "member_import" {
  family                   = local.contract.member_import.family
  requires_compatibilities = ["FARGATE"]
  network_mode             = "awsvpc"
  cpu                      = local.identity_service.size.cpu
  memory                   = local.identity_service.size.memory
  execution_role_arn       = aws_iam_role.identity_execution["member_import"].arn
  task_role_arn            = aws_iam_role.member_import.arn
  runtime_platform {
    operating_system_family = "LINUX"
    cpu_architecture        = "ARM64"
  }
  volume {
    name = "trust"
  }
  container_definitions = jsonencode([
    merge(local.trust.container, { logConfiguration = local.identity_logs }),
    {
      # The service's Zitadel, for this task alone.
      name             = "zitadel"
      image            = local.identity_images.zitadel
      essential        = false
      command          = ["start", "--masterkeyFromEnv", "--tlsMode", "external"]
      environment      = local.zitadel_environment
      secrets          = local.zitadel_secrets
      linuxParameters  = { initProcessEnabled = true }
      dependsOn        = [local.trust.after]
      mountPoints      = [local.trust.mount]
      healthCheck      = merge(local.health_check, { command = ["CMD", "/app/zitadel", "ready"], startPeriod = 60 })
      logConfiguration = local.identity_logs
    },
    {
      # Its end ends the task. The store's password reaches sqlx as PGPASSWORD (the URL names none); the copy's
      # address is whole in its secret.
      name      = local.contract.member_import.container
      image     = var.dagster_image
      essential = true
      command   = ["/opt/foundation-platform/release/foundation-member-api", "import-gongzzang"]
      environment = [
        { name = "ZITADEL_URL", value = "http://localhost:${local.identity_service.zitadel_port}" },
        { name = "ISSUER_HOST", value = local.identity_issuer.host },
        { name = "FOUNDATION_PLATFORM_MEMBER_IMPORT_DATABASE_URL", value = "postgres://${local.foundation.member_import_username}@${aws_db_instance.platform.address}:${aws_db_instance.platform.port}/${local.foundation.name}?sslmode=verify-full&application_name=foundation-member-import" },
        local.database_roots,
        { name = "FOUNDATION_PLATFORM_MEMBER_API_CONTACT_KEY", value = aws_kms_alias.member_contact.arn },
        { name = "FOUNDATION_PLATFORM_MEMBER_API_CONTACT_KEYS", value = local.contact_keys_url },
        { name = "FOUNDATION_PLATFORM_MEMBER_API_LOOKUP_KEY", value = aws_kms_alias.member_lookup.arn },
        { name = "FOUNDATION_PLATFORM_MEMBER_API_ERASURE_LEDGER", value = "s3://${aws_s3_bucket.audit.id}/${local.erasure_ledger.requests_prefix}" },
        { name = "AWS_REGION", value = local.contract.region },
      ]
      secrets = [
        { name = "PGPASSWORD", valueFrom = "${aws_secretsmanager_secret.foundation_member_import.arn}:password::" },
        { name = "FOUNDATION_PLATFORM_MEMBER_IMPORT_SOURCE_DATABASE_URL", valueFrom = aws_secretsmanager_secret.member_import_source.arn },
        { name = "ZITADEL_TOKEN", valueFrom = "${aws_secretsmanager_secret.identity_member_import.arn}:token::" },
        { name = "ZITADEL_ORGANIZATION", valueFrom = "${aws_secretsmanager_secret.identity_member_import.arn}:organization::" },
        # An old business's standing is asked of the National Tax Service with the member API's data.go.kr key.
        { name = local.contract.member_api.business_registry_key, valueFrom = aws_secretsmanager_secret.source[local.contract.member_api.business_registry_key].arn },
      ]
      dependsOn        = [{ containerName = "zitadel", condition = "HEALTHY" }]
      logConfiguration = local.identity_logs
    },
  ])

  lifecycle {
    enabled = local.identity_runs
  }
}

resource "aws_iam_role" "member_import_launcher" {
  name                 = "${local.contract.member_import.launcher}-launcher"
  assume_role_policy   = data.aws_iam_policy_document.states_assume.json
  permissions_boundary = local.workload_boundary
}

data "aws_iam_policy_document" "member_import_launcher" {
  statement {
    sid       = "RunTheImportTask"
    actions   = ["ecs:RunTask"]
    resources = ["${local.member_import_task}:*"]
    condition {
      test     = "ArnEquals"
      variable = "ecs:cluster"
      values   = [aws_ecs_cluster.platform.arn]
    }
  }
  statement {
    sid       = "FollowIt"
    actions   = ["ecs:DescribeTasks", "ecs:StopTask"]
    resources = ["arn:aws:ecs:${local.contract.region}:${local.contract.account.id}:task/${aws_ecs_cluster.platform.name}/*"]
  }
  statement {
    sid       = "HandItItsRoles"
    actions   = ["iam:PassRole"]
    resources = ["arn:aws:iam::${local.contract.account.id}:role/${local.project}-identity-member_import-execution", aws_iam_role.member_import.arn]
    condition {
      test     = "StringEquals"
      variable = "iam:PassedToService"
      values   = ["ecs-tasks.amazonaws.com"]
    }
  }
  statement {
    sid       = "HearThatItStopped"
    actions   = ["events:DescribeRule", "events:PutRule", "events:PutTargets"]
    resources = ["arn:aws:events:${local.contract.region}:${local.contract.account.id}:rule/StepFunctionsGetEventsForECSTaskRule"]
  }
}

resource "aws_iam_role_policy" "member_import_launcher" {
  name   = "member-import-launcher"
  role   = aws_iam_role.member_import_launcher.id
  policy = data.aws_iam_policy_document.member_import_launcher.json
}

resource "aws_sfn_state_machine" "member_import" {
  name     = local.contract.member_import.launcher
  role_arn = aws_iam_role.member_import_launcher.arn
  type     = "STANDARD"
  definition = jsonencode({
    Comment       = "Imports the old Gongzzang's members (config/gongzzang-member-import.contract.json)."
    QueryLanguage = "JSONata"
    StartAt       = "Import"
    States = {
      Import = {
        Type     = "Task"
        Resource = "arn:aws:states:::ecs:runTask.sync"
        Arguments = {
          Cluster                  = aws_ecs_cluster.platform.arn
          TaskDefinition           = local.member_import_task
          CapacityProviderStrategy = [for each in local.contract.ecs.run_capacity_provider_strategy : { CapacityProvider = each.capacityProvider, Weight = each.weight }]
          NetworkConfiguration = {
            AwsvpcConfiguration = {
              Subnets        = local.egress_subnets
              SecurityGroups = [aws_security_group.tasks.id]
              AssignPublicIp = "DISABLED"
            }
          }
        }
        End = true
      }
    }
  })
  depends_on = [aws_iam_role_policy.member_import_launcher]

  lifecycle {
    enabled = local.identity_runs
  }
}
