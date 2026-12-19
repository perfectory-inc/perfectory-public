# The principals' clients as SSM parameters (W128 L2, root ADR-0624's 2026-12-04 note), where each had a Secrets
# Manager secret: a standard parameter is free where a secret is 0.40 USD a month, and none of these rotates (Cognito
# keeps a client's secret for the client's life). Per principal, its client id (String) and secret (SecureString); the
# catalog's address once for all (String). ECS injects a parameter whole (it has no JSON key, as a secret has), and a
# lane reads its six in one GetParameters (orchestration/foundation_dagster/collect_lane.py catalog_client). The names are
# /<catalog>/principal/<principal>/<field> and /<catalog>/catalog/<field>; the platform stack (infra/aws collect.tf,
# maintenance.tf) and the lane code name them the same way.
#
# One customer managed key encrypts the secrets, and a reader decrypts only its own, through SSM, by SSM's encryption
# context PARAMETER_ARN (https://docs.aws.amazon.com/kms/latest/developerguide/services-parameter-store.html). The lanes'
# readers are the platform's run roles: the key's policy hands decryption through SSM to IAM for the run-role path
# alone, and each run role's own IAM policy names the one client secret it may decrypt (infra/aws collect.tf,
# maintenance.tf). So the policy's size does not grow with the lanes (a statement per lane reached 88 % of KMS's 32,768
# with 51 principals, 2026-12-04; root ADR-0624's 2026-12-04 note, coordinator decision E). The few other readers (the
# reconciler, CI's roles) are named here, by aws:PrincipalArn, not as principals, so no role need exist
# when the policy is put. The account's root administers the key and does no other cryptography. CI's plan role
# decrypts through SSM to refresh (provider 6.72.0 reads a parameter decrypted), its apply role encrypts too; both see
# only values this stack's state already holds (the client secret is Cognito's computed attribute, identity.tf).

locals {
  parameter_path = "/${local.name}"
  parameter_arn  = "arn:aws:ssm:${local.region}:${local.account}:parameter${local.parameter_path}"
  # The catalog's address, the same for every principal.
  catalog_parameters = {
    token_uri   = local.token_url
    scope       = local.catalog_scope
    catalog_uri = "${local.catalog_url}/catalog"
    warehouse   = local.env.warehouse.bucket
  }
  # The readers named here, each with the principals whose secrets it decrypts. The lanes' run roles and the
  # maintenance Spark task's execution role sit under the run-role path and are IAM's to scope (DelegateTheRunRoles).
  secret_readers = merge(
    # The reconciler's execution role, which the acceptance task runs under too.
    { operator = { role = "/${aws_iam_role.reconciler_execution.name}", principals = [local.operator] } },
    # The platform's readers (identity.tf), each its own client alone; the roles are the platform stack's, named here.
    { for name, role in local.readers : "reader-${name}" => { role = "/${role}", principals = [name] } },
    # The load test's task (infra/aws check.tf load), round 2's catalog flow: the checks' reader client, read-only.
    { for name in keys(local.readers) : "load-${name}" => { role = "/${local.platform.checks.load.task_role}", principals = [name] } },
    # The services (identity.tf): the execution role that injects the client into the task, its own alone.
    { for name in keys(local.services) : "service-${name}" => { role = "/${local.service_execution_roles[name]}", principals = [name] } },
  )
  via_ssm = "ssm.${local.region}.amazonaws.com"
}

data "aws_iam_policy_document" "parameters_key" {
  # The run roles (every lane's, and the maintenance Spark task's execution role): the account's IAM decides which of
  # them decrypts which secret, through SSM only; each one's own policy names its own client secret.
  statement {
    sid       = "DelegateTheRunRoles"
    actions   = ["kms:Decrypt"]
    resources = ["*"]
    principals {
      type        = "AWS"
      identifiers = ["arn:aws:iam::${local.account}:root"]
    }
    condition {
      test     = "ArnLike"
      variable = "aws:PrincipalArn"
      values   = ["arn:aws:iam::${local.account}:role${local.platform.ecs.run_role_path}*"]
    }
    condition {
      test     = "StringEquals"
      variable = "kms:ViaService"
      values   = [local.via_ssm]
    }
    condition {
      test     = "StringLike"
      variable = "kms:EncryptionContext:PARAMETER_ARN"
      values   = ["${local.parameter_arn}/principal/*/client_secret"]
    }
  }
  statement {
    sid = "TheAccountAdministersTheKey"
    actions = [
      "kms:CancelKeyDeletion",
      "kms:CreateAlias",
      "kms:DeleteAlias",
      "kms:Describe*",
      "kms:DisableKey",
      "kms:DisableKeyRotation",
      "kms:EnableKey",
      "kms:EnableKeyRotation",
      "kms:Get*",
      "kms:List*",
      "kms:PutKeyPolicy",
      "kms:RevokeGrant",
      "kms:RotateKeyOnDemand",
      "kms:ScheduleKeyDeletion",
      "kms:TagResource",
      "kms:UntagResource",
      "kms:UpdateAlias",
      "kms:UpdateKeyDescription",
    ]
    resources = ["*"]
    principals {
      type        = "AWS"
      identifiers = ["arn:aws:iam::${local.account}:root"]
    }
  }
  dynamic "statement" {
    for_each = local.secret_readers
    content {
      sid       = "Reader-${statement.key}"
      actions   = ["kms:Decrypt"]
      resources = ["*"]
      principals {
        type        = "AWS"
        identifiers = ["*"]
      }
      condition {
        test     = "ArnEquals"
        variable = "aws:PrincipalArn"
        values   = ["arn:aws:iam::${local.account}:role${statement.value.role}"]
      }
      condition {
        test     = "StringEquals"
        variable = "kms:ViaService"
        values   = [local.via_ssm]
      }
      condition {
        test     = "StringEquals"
        variable = "kms:EncryptionContext:PARAMETER_ARN"
        values   = [for principal in statement.value.principals : "${local.parameter_arn}/principal/${principal}/client_secret"]
      }
    }
  }
  statement {
    sid       = "CiPlanRefreshes"
    actions   = ["kms:Decrypt"]
    resources = ["*"]
    principals {
      type        = "AWS"
      identifiers = ["*"]
    }
    condition {
      test     = "ArnEquals"
      variable = "aws:PrincipalArn"
      values   = ["arn:aws:iam::${local.account}:role${local.platform.ci.path}${local.platform.ci.plan.role}"]
    }
    condition {
      test     = "StringEquals"
      variable = "kms:ViaService"
      values   = [local.via_ssm]
    }
    condition {
      test     = "StringLike"
      variable = "kms:EncryptionContext:PARAMETER_ARN"
      values   = ["${local.parameter_arn}/*"]
    }
  }
  statement {
    sid       = "CiApplyWrites"
    actions   = ["kms:Decrypt", "kms:Encrypt"]
    resources = ["*"]
    principals {
      type        = "AWS"
      identifiers = ["*"]
    }
    condition {
      test     = "ArnEquals"
      variable = "aws:PrincipalArn"
      values   = ["arn:aws:iam::${local.account}:role${local.platform.ci.path}${local.platform.ci.apply.role}"]
    }
    condition {
      test     = "StringEquals"
      variable = "kms:ViaService"
      values   = [local.via_ssm]
    }
    condition {
      test     = "StringLike"
      variable = "kms:EncryptionContext:PARAMETER_ARN"
      values   = ["${local.parameter_arn}/*"]
    }
  }
}

# Yearly rotation, as the edge states' key (infra/aws-ci): the old material stays to decrypt what it encrypted.
resource "aws_kms_key" "parameters" {
  description             = "The ${local.env.title} principals' client secrets in SSM Parameter Store (${local.parameter_path}/principal/*/client_secret)."
  enable_key_rotation     = true
  deletion_window_in_days = 30
  policy                  = data.aws_iam_policy_document.parameters_key.json
}

resource "aws_kms_alias" "parameters" {
  name          = "alias/${local.name}-parameters"
  target_key_id = aws_kms_key.parameters.key_id
}

resource "aws_ssm_parameter" "client_id" {
  for_each    = local.principals
  name        = "${local.parameter_path}/principal/${each.key}/client_id"
  description = "OAuth2 client id of the ${local.env.title} principal ${each.key}."
  type        = "String"
  value       = aws_cognito_user_pool_client.principal[each.key].id
}

resource "aws_ssm_parameter" "client_secret" {
  for_each    = local.principals
  name        = "${local.parameter_path}/principal/${each.key}/client_secret"
  description = "OAuth2 client secret of the ${local.env.title} principal ${each.key}."
  type        = "SecureString"
  key_id      = aws_kms_key.parameters.arn
  value       = aws_cognito_user_pool_client.principal[each.key].client_secret
}

resource "aws_ssm_parameter" "catalog" {
  for_each    = local.catalog_parameters
  name        = "${local.parameter_path}/catalog/${each.key}"
  description = "The ${local.env.title} catalog's ${each.key}, the same for every principal."
  type        = "String"
  value       = each.value
}
