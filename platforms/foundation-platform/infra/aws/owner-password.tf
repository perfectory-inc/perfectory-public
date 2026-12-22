# The owner's password's move to the AWS Zitadel ends here
# (coordinator 2026-12-11). Its `set` ran in the 2026-12-10 window and deleted the ciphertext; the host exports nothing
# more (its script is gone). What is left is the key's deletion, behind one gate:
#
# The task runs its own Zitadel (as the config task, identity-config.tf: nothing else in the VPC reaches Zitadel's port)
# and `signed-in` (the code location's image, orchestration/foundation_dagster/owner_password.py), which asks that Zitadel's
# event store for the owner's newest user.human.password.check.succeeded and fails without one (fail closed). Only
# after it exits 0 does the same step schedule the key's deletion (7 days, cancellable in that window) and delete its
# alias, as the applier (infra/aws-ci apply.tf KeepTheProjectsKeys, NameTheProjectsKeys). OpenTofu forgets the key and
# its alias (the removed blocks below): destroying them in the plan would run whether or not the gate passed. A failed
# gate fails the apply; the step stays tainted and the next apply asks again.
#
# Once the deletion is scheduled the task, this step and owner_password.py go (cleanup ledger).

locals {
  owner_password_key_alias = "alias/${local.project}-owner-password-move"
}

removed {
  from = aws_kms_key.owner_password
  lifecycle {
    destroy = false
  }
}

removed {
  from = aws_kms_alias.owner_password
  lifecycle {
    destroy = false
  }
}

resource "aws_ecs_task_definition" "owner_password" {
  family                   = "${local.project}-identity-owner-password"
  requires_compatibilities = ["FARGATE"]
  network_mode             = "awsvpc"
  cpu                      = local.identity_service.size.cpu
  memory                   = local.identity_service.size.memory
  execution_role_arn       = aws_iam_role.identity_execution["owner_password"].arn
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
      # The service's Zitadel, for this task alone (identity-config.tf).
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
      # Its end ends the task.
      name      = "signed-in"
      image     = var.dagster_image
      essential = true
      command   = ["python", "orchestration/foundation_dagster/owner_password.py", "signed-in"]
      environment = [
        { name = "ZITADEL_URL", value = "http://localhost:${local.identity_service.zitadel_port}" },
        { name = "ISSUER_HOST", value = local.identity_issuer.host },
      ]
      secrets = [
        { name = "ADMIN_TOKEN", valueFrom = "${aws_secretsmanager_secret.identity_tokens.arn}:admin::" },
        { name = "OWNER_SUBJECT", valueFrom = "${aws_secretsmanager_secret.identity_results.arn}:owner_subject::" },
      ]
      dependsOn        = [{ containerName = "zitadel", condition = "HEALTHY" }]
      logConfiguration = local.identity_logs
    },
  ])

  lifecycle {
    enabled = local.identity_runs
  }
}

resource "terraform_data" "owner_password" {
  triggers_replace = {
    step = "signed-in"
  }
  provisioner "local-exec" {
    interpreter = ["bash", "-c"]
    # The gate, then the key: describe it by its alias; schedule its deletion unless it is pending already, then delete
    # the alias. An alias that is gone (NotFoundException) means a former run did both.
    command = <<-EOT
      set -euo pipefail
      "${path.module}/pre-deploy.sh"
      if ! state="$(aws kms describe-key --region "$REGION" --key-id "$KEY_ALIAS" --query '[KeyMetadata.KeyId, KeyMetadata.KeyState]' --output text 2>&1)"; then
        if grep -q NotFoundException <<<"$state"; then printf 'owner password: %s is gone; a former run scheduled the key\n' "$KEY_ALIAS"; exit 0; fi
        printf '%s\n' "$state" >&2; exit 1
      fi
      read -r key key_state <<<"$state"
      if [ "$key_state" != PendingDeletion ]; then
        aws kms schedule-key-deletion --region "$REGION" --key-id "$key" --pending-window-in-days 7 --query DeletionDate --output text
      fi
      aws kms delete-alias --region "$REGION" --alias-name "$KEY_ALIAS"
      printf 'owner password: the owner signed in on AWS; key %s is scheduled for deletion and its alias is gone\n' "$key"
    EOT
    environment = merge(local.identity_run_environment, {
      TASK_DEFINITION = "${aws_ecs_task_definition.owner_password.family}:${aws_ecs_task_definition.owner_password.revision}"
      KEY_ALIAS       = local.owner_password_key_alias
    })
  }
  depends_on = [terraform_data.identity_config, aws_iam_role_policy.identity_execution]

  lifecycle {
    enabled = local.identity_runs
  }
}
