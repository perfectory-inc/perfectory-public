# Machine identity (coordinator 2026-11-27): one Cognito app client per principal, OAuth2 client credentials.
# The principals are the contract's (identity.principals: the operator, and dev's probes) and, in prod, one per lane
# the generated declaration grants a table (config/lakekeeper-declaration.v1.json, from the pipeline graph): a lane's
# client parameters are read only by that lane's run role (infra/aws collect.tf), with the catalog's address beside
# them, so the lane takes everything in one call (parameters.tf; orchestration/dagster/aws/collect_lane.py catalog_client).
# Lakekeeper accepts OIDC JWTs only and has no AWS IAM login (upstream authentication, v0.15.1), so a job proves
# who it is with its client's secret, which only its own task's execution role can inject (probes.tf). The
# principals are the contract's (identity.principals); the catalog admits the declared ones only (catalog.tf).
#
# The client secret is Cognito's: OpenTofu's aws_cognito_user_pool_client returns it as a computed attribute, so,
# unlike every other secret of the platform, it is in this stack's state (provider 6.72.0 has no write-only form).
# The state bucket is private, versioned and encrypted, and only the applying SSO role reads it. Accepted for prod
# too (root ADR-0624 decision 4-5; ADR-0619 §4's 2026-11-27 note).

locals {
  lane_principals = { for lane, grants in local.declared.lanes : lane => {
    declared             = true
    scopes               = [local.env.identity.scope]
    access_token_minutes = local.env.identity.lane_access_token_minutes
  } }
  # The maintenance principal (root ADR-0632), where the catalog declares tables (prod): `write` on every one of them
  # (reconciler.tf), its slot read only by the maintenance Spark task's execution role (infra/aws maintenance.tf).
  maintenance_principals = length(local.declared.tables) == 0 ? {} : { (local.platform.maintenance.principal) = {
    declared             = true
    scopes               = [local.env.identity.scope]
    access_token_minutes = local.env.identity.lane_access_token_minutes
  } }
  principals = merge(local.env.identity.principals, local.lane_principals, local.maintenance_principals)
  # A lane's run role name, the same text as infra/aws collect.tf's (IAM's 64 cap, incident: B2 plan).
  project          = local.platform.tags.project
  collect          = local.platform.collect
  lane_role_suffix = { for id, lane in local.collect.lanes : id => length("${local.project}-${lane.role}") <= 64 ? lane.role : "${substr(lane.role, 0, 54 - length(local.project))}-${substr(sha256("${local.project}-${lane.role}"), 0, 8)}" }
}

resource "aws_cognito_user_pool" "machines" {
  name                = local.name
  user_pool_tier      = "LITE"
  deletion_protection = local.env.identity.deletion_protection
  # No people: nobody signs up, and no user is ever made.
  admin_create_user_config {
    allow_admin_create_user_only = true
  }
}

# The token endpoint's host (<prefix>.auth.<region>.amazoncognito.com/oauth2/token).
resource "aws_cognito_user_pool_domain" "machines" {
  domain       = local.env.identity.domain_prefix
  user_pool_id = aws_cognito_user_pool.machines.id
}

resource "aws_cognito_resource_server" "catalog" {
  identifier   = local.env.identity.resource_server
  name         = local.env.identity.resource_server
  user_pool_id = aws_cognito_user_pool.machines.id
  scope {
    scope_name        = local.env.identity.scope
    scope_description = "Call the ${local.env.title} catalog"
  }
  # dev: a second scope that is not the catalog's, so a token carrying only it must be refused (T6).
  dynamic "scope" {
    for_each = local.env.identity.other_scope == null ? [] : [local.env.identity.other_scope]
    content {
      scope_name        = scope.value
      scope_description = "Not the catalog (negative test)"
    }
  }
}

resource "aws_cognito_user_pool_client" "principal" {
  for_each                             = local.principals
  name                                 = "${local.name}-${each.key}"
  user_pool_id                         = aws_cognito_user_pool.machines.id
  generate_secret                      = true
  allowed_oauth_flows_user_pool_client = true
  allowed_oauth_flows                  = ["client_credentials"]
  allowed_oauth_scopes                 = [for scope in each.value.scopes : "${aws_cognito_resource_server.catalog.identifier}/${scope}"]
  supported_identity_providers         = ["COGNITO"]
  explicit_auth_flows                  = ["ALLOW_REFRESH_TOKEN_AUTH"]
  access_token_validity                = each.value.access_token_minutes
  id_token_validity                    = each.value.access_token_minutes
  token_validity_units {
    access_token = "minutes"
    id_token     = "minutes"
  }
  enable_token_revocation       = true
  prevent_user_existence_errors = "ENABLED"
}

# Each principal's id and secret as one Secrets Manager secret: the shape before the parameters (parameters.tf, W128 L2).
# Nothing reads them since the release that reads the parameters; they go once that release is live (W128 L2 (c)).
resource "aws_secretsmanager_secret" "principal" {
  for_each                = local.principals
  name                    = "${local.name}/principal-${each.key}"
  description             = "OAuth2 client credentials of the ${local.env.title} principal ${each.key}."
  recovery_window_in_days = local.env.secret_recovery_days
}

resource "aws_secretsmanager_secret_version" "principal" {
  for_each  = local.principals
  secret_id = aws_secretsmanager_secret.principal[each.key].id
  # The client and where to use it: a job reads one slot. Write-only, so a changed address needs a new version.
  secret_string_wo = jsonencode({
    client_id     = aws_cognito_user_pool_client.principal[each.key].id
    client_secret = aws_cognito_user_pool_client.principal[each.key].client_secret
    token_uri     = local.token_url
    scope         = local.catalog_scope
    catalog_uri   = "${local.catalog_url}/catalog"
    warehouse     = local.env.warehouse.bucket
  })
  secret_string_wo_version = 1
}

# A lane's slot refuses every reader but that lane's run role (the platform contract names the role and its path),
# the applier included, as the platform's source key slots do (infra/aws collect.tf).
data "aws_iam_policy_document" "lane_principal" {
  for_each = local.lane_principals
  statement {
    sid       = "OnlyItsLaneReads"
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
      values   = ["arn:aws:iam::${local.account}:role${local.platform.ecs.run_role_path}${local.project}-${local.lane_role_suffix[each.key]}"]
    }
  }
}

resource "aws_secretsmanager_secret_policy" "lane_principal" {
  for_each            = local.lane_principals
  secret_arn          = aws_secretsmanager_secret.principal[each.key].arn
  policy              = data.aws_iam_policy_document.lane_principal[each.key].json
  block_public_policy = true
}

# The maintenance principal's slot, the same: only the maintenance Spark task's execution role reads it (to inject it).
data "aws_iam_policy_document" "maintenance_principal" {
  for_each = local.maintenance_principals
  statement {
    sid       = "OnlyTheMaintenanceSparkTaskReads"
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
      values   = ["arn:aws:iam::${local.account}:role${local.platform.ecs.run_role_path}${local.platform.tags.project}-${local.platform.maintenance.spark_execution_role}"]
    }
  }
}

resource "aws_secretsmanager_secret_policy" "maintenance_principal" {
  for_each            = local.maintenance_principals
  secret_arn          = aws_secretsmanager_secret.principal[each.key].arn
  policy              = data.aws_iam_policy_document.maintenance_principal[each.key].json
  block_public_policy = true
}

locals {
  token_url = "https://${aws_cognito_user_pool_domain.machines.domain}.auth.${local.region}.amazoncognito.com/oauth2/token"
}

output "issuer" {
  value = local.issuer
}

output "token_url" {
  value = local.token_url
}

# Client ids name the principals in Lakekeeper (oidc~<client id>); they are identifiers, not secrets.
output "principals" {
  value = { for name, client in aws_cognito_user_pool_client.principal : name => client.id }
}
