# Machine identity (coordinator 2026-11-27): one Cognito app client per principal, OAuth2 client credentials.
# The principals are the contract's (identity.principals: the operator) and, in prod, one per lane
# the generated declaration grants a table (config/lakekeeper-declaration.v1.json, from the pipeline graph): a lane's
# client parameters are read only by that lane's run role (infra/aws collect.tf), with the catalog's address beside
# them, so the lane takes everything in one call (parameters.tf; orchestration/foundation_dagster/collect_lane.py catalog_client).
# Lakekeeper accepts OIDC JWTs only and has no AWS IAM login (upstream authentication, v0.15.1), so a job proves
# who it is with its client's secret, which only its own task's execution role can inject (probes.tf). The
# principals are the contract's (identity.principals); the catalog admits the declared ones only (catalog.tf).
#
# The client secret is Cognito's: OpenTofu's aws_cognito_user_pool_client returns it as a computed attribute, so,
# unlike this stack's other secrets, it is in the state (provider 6.72.0 has no write-only form).
# The state bucket is private, versioned and encrypted. Its readers are the account's people and the CI's own roles
# (contract secrets.state_readers), the plan role a worker branch's push assumes among them, so the state is kept as a
# secret is.

locals {
  lane_principals = { for lane, grants in local.declared.lanes : lane => {
    declared             = true
    scopes               = [local.env.identity.scope]
    access_token_minutes = local.env.identity.lane_access_token_minutes
  } }
  # The maintenance principal, where the catalog declares tables (prod): `write` on every one of them
  # (reconciler.tf), its slot read only by the maintenance Spark task's execution role (infra/aws maintenance.tf).
  maintenance_principals = length(local.declared.tables) == 0 ? {} : { (local.platform.maintenance.principal) = {
    declared             = true
    scopes               = [local.env.identity.scope]
    access_token_minutes = local.env.identity.lane_access_token_minutes
  } }
  # The masked-lot training's principal, where the catalog declares tables (prod): `select` on every
  # one of them (reconciler.tf), its slot read only by the matching task's execution role (infra/aws matching.tf), which
  # sits under the run-role path as the maintenance task's does.
  matching_principals = length(local.declared.tables) == 0 ? {} : { (local.platform.matching.principal) = {
    declared             = true
    scopes               = [local.env.identity.scope]
    access_token_minutes = local.env.identity.lane_access_token_minutes
  } }
  # The platform's readers, where the catalog declares tables (prod): one principal per
  # reader, each with `select` on every declared table (reconciler.tf) and nothing else, its client decrypted by that
  # reader's role alone (parameters.tf). {principal: the role that reads its client}: the check task's now (infra/aws
  # check.tf); the Dawneer server's joins here the same way.
  readers = length(local.declared.tables) == 0 ? {} : {
    (local.platform.checks.catalog_principal) = local.platform.ci.check.task.role
  }
  reader_principals = { for name in keys(local.readers) : name => {
    declared             = true
    scopes               = [local.env.identity.scope]
    access_token_minutes = local.env.identity.lane_access_token_minutes
  } }
  principals = merge(local.env.identity.principals, local.lane_principals, local.maintenance_principals, local.matching_principals, local.reader_principals)
  # Each principal's roles, by ARN: the subject of the token AWS gives a role, and its name in the catalog
  # (reconciler.tf). A lane with a task of its own has two; the platform stack makes them (infra/aws).
  run_role = "arn:aws:iam::${local.account}:role${local.platform.ecs.run_role_path}${local.project}-"
  roles = merge(
    { for lane in keys(local.lane_principals) : lane => concat(
      ["${local.run_role}${local.lane_role_suffix[lane]}"],
      try(local.collect.lanes[lane].task, local.collect.lanes[lane].files.task, null) == null ? [] : ["${local.run_role}${local.collect.lanes[lane].role}-task"],
    ) },
    { for name in keys(local.maintenance_principals) : name => ["${local.run_role}${local.platform.maintenance.spark_task_role}"] },
    { for name in keys(local.matching_principals) : name => ["${local.run_role}${local.platform.matching.task_role}"] },
    { for name, role in local.readers : name => [
      "arn:aws:iam::${local.account}:role/${role}",
      "arn:aws:iam::${local.account}:role/${local.platform.checks.load.task_role}",
      "${local.run_role}${local.platform.contract_check.role}",
    ] },
    { (local.operator) = ["arn:aws:iam::${local.account}:role/${local.name}-reconciler"] },
  )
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
