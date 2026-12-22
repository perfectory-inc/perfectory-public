# The erasure run (owner 2026-12-19, items 13 and 16; contract privacy, config/privacy-retention.contract.json): its run
# role, under the run path Dagster may pass, and the one-off task that deletes the erased members' Zitadel users.
#
# The run (orchestration/foundation_dagster/privacy.py) reads the requests and writes the results of the erasure ledger
# in the audit bucket and runs the member API's `erase` as the erasure role. For Zitadel it starts the state machine
# `launcher` with the subjects alone: the machine refuses anything but digits and commas and starts the task with its
# command fixed, so no run can change what the task runs nor hand it another role (ECS lets RunTask's caller override
# both). The task runs its own Zitadel, as the owner's password gate's (owner-password.tf: nothing else in the VPC
# reaches Zitadel's port), beside a container of the code location's image that calls Zitadel with the identity setup's
# admin token, which only the task's execution role injects, and refuses any subject that is not a member.
#
# The photos of a listing past its period are deleted by this run alone: on R2 with its own alias of the credential
# vendor (collect.tf vendor_lanes: read-write on the photo prefix only), and in the copy bucket with s3:DeleteObject, which
# the copy lane never holds (item 12: the copy is kept by a side that cannot delete).

locals {
  privacy_erase    = local.contract.privacy.erase
  privacy_launcher = "arn:aws:states:${local.contract.region}:${local.contract.account.id}:stateMachine:${local.privacy_erase.launcher}"
  privacy_task     = "arn:aws:ecs:${local.contract.region}:${local.contract.account.id}:task-definition/${local.privacy_erase.zitadel_family}"
  privacy_prefixes = [local.erasure_ledger.requests_prefix, local.erasure_ledger.results_prefix]
  photo_prefixes   = local.lane_prefixes[local.contract.customer_photos.lane].read_prefixes
}

resource "aws_lambda_alias" "privacy_erase" {
  name             = local.privacy_erase.vend_alias
  function_name    = aws_lambda_function.r2_vend.function_name
  function_version = aws_lambda_function.r2_vend.version
}

resource "aws_iam_role" "privacy_erase" {
  name                 = "${local.project}-${local.contract.privacy.erase.role}"
  path                 = local.contract.ecs.run_role_path
  assume_role_policy   = data.aws_iam_policy_document.ecs_tasks_assume.json
  permissions_boundary = local.workload_boundary
}

data "aws_iam_policy_document" "privacy_erase" {
  statement {
    sid       = "ReadTheErasureRoles"
    actions   = ["secretsmanager:GetSecretValue"]
    resources = [aws_secretsmanager_secret.foundation_erasure.arn]
  }
  statement {
    sid       = "ListTheLedger"
    actions   = ["s3:ListBucket"]
    resources = [aws_s3_bucket.audit.arn]
    condition {
      test     = "StringLike"
      variable = "s3:prefix"
      values   = [for prefix in local.privacy_prefixes : "${prefix}*"]
    }
  }
  # Only the results: a request is the member service's to create, and the run reads it by its listing alone.
  statement {
    sid       = "WriteTheResults"
    actions   = ["s3:PutObject"]
    resources = ["${aws_s3_bucket.audit.arn}/${local.erasure_ledger.results_prefix}*"]
  }
  statement {
    sid       = "AskTheVendorForThePhotos"
    actions   = ["lambda:InvokeFunction"]
    resources = [aws_lambda_alias.privacy_erase.arn]
  }
  # A delete in the versioned copy bucket leaves the version noncurrent for the contract's days, then it is gone.
  statement {
    sid       = "ForgetTheCopiedPhotos"
    actions   = ["s3:DeleteObject"]
    resources = [for prefix in local.photo_prefixes : "${aws_s3_bucket.customer_photos.arn}/${prefix}*"]
  }
  # The keys of the photos it deleted and of the markers it swept, for the listing API to purge from Cloudflare's cache.
  statement {
    sid       = "PurgeThePhotosItHid"
    actions   = ["sqs:SendMessage"]
    resources = [aws_sqs_queue.listing_photo_purge.arn]
  }
  statement {
    sid       = "StartTheZitadelErase"
    actions   = ["states:StartExecution"]
    resources = [local.privacy_launcher]
  }
  statement {
    sid       = "FollowIt"
    actions   = ["states:DescribeExecution"]
    resources = ["arn:aws:states:${local.contract.region}:${local.contract.account.id}:execution:${local.privacy_erase.launcher}:*"]
  }
}

resource "aws_iam_role_policy" "privacy_erase" {
  name   = "privacy-erase"
  role   = aws_iam_role.privacy_erase.id
  policy = data.aws_iam_policy_document.privacy_erase.json
}

resource "aws_ecs_task_definition" "privacy_erase" {
  family                   = local.privacy_erase.zitadel_family
  requires_compatibilities = ["FARGATE"]
  network_mode             = "awsvpc"
  cpu                      = local.identity_service.size.cpu
  memory                   = local.identity_service.size.memory
  execution_role_arn       = aws_iam_role.identity_execution["erase"].arn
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
      # Its end ends the task; the run passes the subjects in its overrides.
      name      = local.privacy_erase.zitadel_container
      image     = var.dagster_image
      essential = true
      command   = ["python", "orchestration/foundation_dagster/privacy.py", "delete-subjects"]
      environment = [
        { name = "ZITADEL_URL", value = "http://localhost:${local.identity_service.zitadel_port}" },
        { name = "ISSUER_HOST", value = local.identity_issuer.host },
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

resource "aws_iam_role" "privacy_launcher" {
  name                 = "${local.contract.privacy.erase.launcher}-launcher"
  assume_role_policy   = data.aws_iam_policy_document.states_assume.json
  permissions_boundary = local.workload_boundary
}

data "aws_iam_policy_document" "privacy_launcher" {
  statement {
    sid       = "RunTheZitadelTask"
    actions   = ["ecs:RunTask"]
    resources = ["${local.privacy_task}:*"]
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
    sid       = "HandItItsExecutionRole"
    actions   = ["iam:PassRole"]
    resources = ["arn:aws:iam::${local.contract.account.id}:role/${local.project}-identity-erase-execution"]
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

resource "aws_iam_role_policy" "privacy_launcher" {
  name   = "privacy-launcher"
  role   = aws_iam_role.privacy_launcher.id
  policy = data.aws_iam_policy_document.privacy_launcher.json
}

resource "aws_sfn_state_machine" "privacy_erase" {
  name     = local.contract.privacy.erase.launcher
  role_arn = aws_iam_role.privacy_launcher.arn
  type     = "STANDARD"
  definition = jsonencode({
    Comment       = "Deletes the erased members' Zitadel users (config/privacy-retention.contract.json)."
    QueryLanguage = "JSONata"
    StartAt       = "OnlySubjects"
    States = {
      OnlySubjects = {
        Type = "Choice"
        Choices = [{
          Condition = "{% $type($states.input.subjects) = 'string' and $contains($states.input.subjects, /^[0-9]+(,[0-9]+)*$/) %}"
          Next      = "DeleteTheUsers"
        }]
        Default = "NotSubjects"
      }
      NotSubjects = {
        Type  = "Fail"
        Error = "NotSubjects"
        Cause = "The input is {\"subjects\": \"<Zitadel user id>,...\"}, digits and commas only."
      }
      DeleteTheUsers = {
        Type     = "Task"
        Resource = "arn:aws:states:::ecs:runTask.sync"
        Arguments = {
          Cluster                  = aws_ecs_cluster.platform.arn
          TaskDefinition           = local.privacy_task
          CapacityProviderStrategy = [for each in local.contract.ecs.run_capacity_provider_strategy : { CapacityProvider = each.capacityProvider, Weight = each.weight }]
          NetworkConfiguration = {
            AwsvpcConfiguration = {
              Subnets        = local.egress_subnets
              SecurityGroups = [aws_security_group.tasks.id]
              AssignPublicIp = "DISABLED"
            }
          }
          Overrides = {
            ContainerOverrides = [{
              Name        = local.privacy_erase.zitadel_container
              Environment = [{ Name = local.privacy_erase.subjects_env, Value = "{% $states.input.subjects %}" }]
            }]
          }
        }
        End = true
      }
    }
  })
  depends_on = [aws_iam_role_policy.privacy_launcher]

  lifecycle {
    enabled = local.identity_runs
  }
}
