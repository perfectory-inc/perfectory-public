# The owner's password moves to the AWS Zitadel once (W130c, coordinator 2026-12-10, option B; root ADR-0644 2026-12-10
# addendum 2; config/owner-password-move.contract.json says why and how).
#
# The key: RSA, encrypt and decrypt. Its public half is in the contract (read once with SSO after this file's first
# apply: `aws kms get-public-key`); the host encrypts the owner's bcrypt hash to it (scripts/ops/owner-password-export.sh).
# Its private half never leaves KMS, and only this file's task role may decrypt. Once the owner signs in on AWS the key
# goes (cleanup ledger: schedule its deletion). An asymmetric key has no automatic rotation.
#
# The task: its own Zitadel (as the config task, identity-config.tf: nothing else in the VPC reaches Zitadel's port) and
# `set` (the code location's image, orchestration/dagster/aws/owner_password.py), which fetches the export the locals
# below name through its own alias of the credential vendor (read-write on the move's prefix alone, collect.tf
# vendor_lanes), checks its pinned sha256, decrypts it, sets it as the owner's password with the setup task's admin token
# and deletes it. It runs when the name or digest changes, once: the export is gone after it.

locals {
  owner_password_move = jsondecode(file("${path.module}/../../config/owner-password-move.contract.json"))
  # The window's export (`<date>-owner-password`) and its ciphertext's sha256, read from the host job's log line, both
  # or neither. Null: nothing runs. 2026-12-10: the host's bronze_ledger_export at 08:33:03Z (journal, W130c window).
  owner_password_export = "2026-12-10-owner-password"
  owner_password_sha256 = "40abd2f7b2935c375da84fbb9f76c2f69a15f4977dc3dc4e77aa9cad2f9f5352" # gitleaks:allow (the ciphertext's sha256, not a secret)
  owner_password_role   = "perfectory-platform-identity-owner-password"
}

data "aws_iam_policy_document" "owner_password_key" {
  statement {
    sid = "TheAccountAdministersTheKey"
    actions = [
      "kms:CancelKeyDeletion",
      "kms:CreateAlias",
      "kms:DeleteAlias",
      "kms:Describe*",
      "kms:DisableKey",
      "kms:EnableKey",
      "kms:Get*",
      "kms:List*",
      "kms:PutKeyPolicy",
      "kms:RevokeGrant",
      "kms:ScheduleKeyDeletion",
      "kms:TagResource",
      "kms:UntagResource",
      "kms:UpdateAlias",
      "kms:UpdateKeyDescription",
    ]
    resources = ["*"]
    principals {
      type        = "AWS"
      identifiers = ["arn:aws:iam::${local.contract.account.id}:root"]
    }
  }
  statement {
    sid       = "OnlyTheMoveDecrypts"
    actions   = ["kms:Decrypt"]
    resources = ["*"]
    principals {
      type        = "AWS"
      identifiers = ["*"]
    }
    condition {
      test     = "ArnEquals"
      variable = "aws:PrincipalArn"
      values   = ["arn:aws:iam::${local.contract.account.id}:role/${local.owner_password_role}"]
    }
    condition {
      test     = "StringEquals"
      variable = "kms:EncryptionAlgorithm"
      values   = [local.owner_password_move.algorithm]
    }
  }
}

# The owner's address (contract email_secret): personal data, so not in this public repository. The stack makes it
# empty; the coordinator writes its value once with SSO before the window's set, which refuses an empty one.
resource "aws_secretsmanager_secret" "owner_email" {
  name        = local.owner_password_move.email_secret
  description = "The owner's sign-in address on the AWS Zitadel, set verified by the owner password move (W130c)."
}

resource "aws_kms_key" "owner_password" {
  description              = "The owner's password's move to the AWS Zitadel: the host encrypts its hash to the public half (W130c, root ADR-0644)."
  key_usage                = "ENCRYPT_DECRYPT"
  customer_master_key_spec = local.owner_password_move.key_spec
  enable_key_rotation      = false
  deletion_window_in_days  = 7
  policy                   = data.aws_iam_policy_document.owner_password_key.json
}

resource "aws_kms_alias" "owner_password" {
  name          = local.owner_password_move.key_alias
  target_key_id = aws_kms_key.owner_password.key_id
}

resource "aws_lambda_alias" "owner_password" {
  name             = local.owner_password_move.vend_alias
  function_name    = aws_lambda_function.r2_vend.function_name
  function_version = aws_lambda_function.r2_vend.version
}

resource "aws_iam_role" "owner_password" {
  count                = local.identity_runs ? 1 : 0
  name                 = local.owner_password_role
  assume_role_policy   = data.aws_iam_policy_document.ecs_tasks_assume.json
  permissions_boundary = local.workload_boundary
}

data "aws_iam_policy_document" "owner_password" {
  statement {
    sid       = "AskTheVendorForTheMove"
    actions   = ["lambda:InvokeFunction"]
    resources = [aws_lambda_alias.owner_password.arn]
  }
  statement {
    sid       = "DecryptTheMove"
    actions   = ["kms:Decrypt"]
    resources = [aws_kms_key.owner_password.arn]
  }
}

resource "aws_iam_role_policy" "owner_password" {
  count  = local.identity_runs ? 1 : 0
  name   = "identity-owner-password"
  role   = aws_iam_role.owner_password[0].id
  policy = data.aws_iam_policy_document.owner_password.json
}

resource "aws_ecs_task_definition" "owner_password" {
  count                    = local.identity_runs ? 1 : 0
  family                   = "perfectory-platform-identity-owner-password"
  requires_compatibilities = ["FARGATE"]
  network_mode             = "awsvpc"
  cpu                      = local.identity_service.size.cpu
  memory                   = local.identity_service.size.memory
  execution_role_arn       = aws_iam_role.identity_execution["owner_password"].arn
  task_role_arn            = aws_iam_role.owner_password[0].arn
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
      healthCheck      = { command = ["CMD", "/app/zitadel", "ready"], interval = 15, timeout = 5, retries = 4, startPeriod = 60 }
      logConfiguration = local.identity_logs
    },
    {
      # Its end ends the task.
      name      = "set"
      image     = var.dagster_image
      essential = true
      command = ["python", "orchestration/dagster/aws/owner_password.py", "set",
      coalesce(local.owner_password_export, "none"), coalesce(local.owner_password_sha256, "none")]
      environment = [
        { name = "ZITADEL_URL", value = "http://localhost:${local.identity_service.zitadel_port}" },
        { name = "ISSUER_HOST", value = local.identity_issuer.host },
      ]
      secrets = [
        { name = "ADMIN_TOKEN", valueFrom = "${aws_secretsmanager_secret.identity_tokens.arn}:admin::" },
        { name = "OWNER_SUBJECT", valueFrom = "${aws_secretsmanager_secret.identity_results.arn}:owner_subject::" },
        { name = "OWNER_EMAIL", valueFrom = aws_secretsmanager_secret.owner_email.arn },
      ]
      dependsOn        = [{ containerName = "zitadel", condition = "HEALTHY" }]
      logConfiguration = local.identity_logs
    },
  ])
}

resource "terraform_data" "owner_password" {
  count = local.identity_runs && local.owner_password_export != null && local.owner_password_sha256 != null ? 1 : 0
  triggers_replace = {
    export = local.owner_password_export
    sha256 = local.owner_password_sha256
  }
  provisioner "local-exec" {
    interpreter = ["bash"]
    command     = "${path.module}/pre-deploy.sh"
    environment = merge(local.identity_run_environment, { TASK_DEFINITION = "${aws_ecs_task_definition.owner_password[0].family}:${aws_ecs_task_definition.owner_password[0].revision}" })
  }
  depends_on = [terraform_data.identity_config, aws_iam_role_policy.owner_password, aws_iam_role_policy.identity_execution]
}
