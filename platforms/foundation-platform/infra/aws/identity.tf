# Identity on AWS (owner 2026-12-04: its own service, its databases on the platform instance; coordinator D1, D3:
# https://accounts.perfectory.io since owner 2026-12-23, one task of 0.25 vCPU / 0.5 GB ARM; owner 2026-12-08, D2: a FRESH Zitadel v4, configured
# by the Terraform zitadel provider, the one staff account re-enrolls, no master key moves). The contract's `identity`
# block names everything; nothing is named here.
#
# What runs:
# - the bootstrap task (infra/aws-base foundation-database.tf) makes the `zitadel` and `identity` databases and their roles
#   (identity-bootstrap.sql), with the passwords of the secret `identity.secrets.database`;
# - the Zitadel setup task (`zitadel init`, then `zitadel setup`, every time Zitadel's image changes; Zitadel's docs,
#   CLI: init once per lifecycle, setup for every version). On the first run setup creates the instance: the
#   organization, the owner's account (username identity.zitadel.owner_username, the generated first password of
#   `identity.secrets.owner`, changed at the first sign-in, where the login also enrolls the second factor), the
#   machine user the Terraform zitadel provider signs in as, and Login V2's client. It writes the two users' tokens to
#   the task's own volume, and the last container stores them in `identity.secrets.tokens`; later runs find the
#   instance there and write none;
# - the identity migrate task: the identity ledger's access list, its migrations (the identity image's migrator), the
#   runtime grants and the role check;
# - the service: one task of Zitadel (`zitadel start`, plain HTTP: TLS ends at Cloudflare), Login V2 and cloudflared,
#   which runs the tunnel infra/identity-edge made and reads its token from that stack's secret. Only the public paths
#   reach the task (identity-edge's ingress); staff administer Zitadel through ECS Exec port forwarding.
#
# - the identity config task (identity-config.tf): Zitadel's own configuration, infra/identity-zitadel, applied against
#   the task's own Zitadel after the setup task and before the service.
#
# identity-api (the staff's sessions and policy decisions over the identity ledger) runs in the staff plane's task
# (staff.tf), on its loopback beside its one caller, as on the data host. The issuer's DNS is infra/identity-edge (contract identity.serving).
#
# Everything that runs waits for the identity image (var.identity_image): the release also mirrors Zitadel's,
# Login V2's, cloudflared's and the AWS CLI's images (images.mirrors). Without it a plan makes the databases and
# secrets only.

locals {
  identity          = local.contract.identity
  identity_service  = local.identity.service
  zitadel           = local.identity.zitadel
  identity_runs     = var.identity_image != null
  identity_issuer   = jsondecode(file("${path.module}/../../../identity-platform/config/identity-runtime-endpoints.contract.json")).public_issuer
  identity_platform = "${path.module}/../../../identity-platform"
  # Zitadel and Login V2, one version (Zitadel's releases: the login is released with the core). Pinned here by digest
  # (tools/technology-versions.contract.json keeps it equal); run from their mirror in the private registry (images.mirrors).
  zitadel_pins = {
    zitadel = "ghcr.io/zitadel/zitadel:v4.23.2@sha256:4faf6b9c782592d2292f608baa730b9f93d24bba0104d0eb77475e7f6be95323"
    login   = "ghcr.io/zitadel/zitadel-login:v4.23.2@sha256:a1fb209813750e6ca03b04d204c90c854d9b41ad3faa9951895ad9dc493873bf"
  }
  identity_images = merge(
    { for name, pin in local.zitadel_pins : name => "${local.image_mirrors}@${split("@", pin)[1]}" },
    { for name, reference in local.identity.sidecar_images : name => "${local.image_mirrors}@${local.versions.container_images[reference]}" },
  )
  identity_logs = {
    logDriver = "awslogs"
    options = {
      awslogs-group         = aws_cloudwatch_log_group.identity.name
      awslogs-region        = local.contract.region
      awslogs-stream-prefix = local.identity_service.log_prefix
    }
  }
  # Zitadel's settings, the same for setup and start (Zitadel's docs, Configure, Custom domain, TLS modes): the issuer
  # is the public name on 443 over HTTPS, Zitadel itself serves plain HTTP; its database login owns its database.
  zitadel_environment = [
    { name = "ZITADEL_PORT", value = tostring(local.identity_service.zitadel_port) },
    { name = "ZITADEL_EXTERNALDOMAIN", value = local.identity_issuer.host },
    { name = "ZITADEL_EXTERNALPORT", value = "443" },
    { name = "ZITADEL_EXTERNALSECURE", value = "true" },
    { name = "ZITADEL_TLS_ENABLED", value = "false" },
    # On by default, it sends zitadel.com our instance's domains and its counts of users and organizations every day.
    { name = "ZITADEL_SERVICEPING_ENABLED", value = "false" },
    # The addresses it may not call: every private one but the one beside it (contract identity.hosted_sign_in).
    { name = "ZITADEL_HTTPCLIENT_DENYLIST", value = join(",", local.identity.hosted_sign_in.denied) },
    { name = "ZITADEL_DATABASE_POSTGRES_HOST", value = data.aws_db_instance.platform.address },
    { name = "ZITADEL_DATABASE_POSTGRES_PORT", value = tostring(data.aws_db_instance.platform.port) },
    # Its pool, from the instance's one connection budget (contract database.connection_budget).
    { name = "ZITADEL_DATABASE_POSTGRES_MAXOPENCONNS", value = tostring(local.contract.database.connection_budget.clients.zitadel.per_task) },
    { name = "ZITADEL_DATABASE_POSTGRES_DATABASE", value = local.zitadel.database },
    { name = "ZITADEL_DATABASE_POSTGRES_USER_USERNAME", value = local.zitadel.username },
    { name = "ZITADEL_DATABASE_POSTGRES_USER_SSL_MODE", value = "verify-full" },
    { name = "ZITADEL_DATABASE_POSTGRES_USER_SSL_ROOTCERT", value = module.database_trust.file },
    # `init` runs as the same login on the database the bootstrap made (Zitadel's docs, Database: an existing database).
    { name = "ZITADEL_DATABASE_POSTGRES_ADMIN_USERNAME", value = local.zitadel.username },
    { name = "ZITADEL_DATABASE_POSTGRES_ADMIN_SSL_MODE", value = "verify-full" },
    { name = "ZITADEL_DATABASE_POSTGRES_ADMIN_SSL_ROOTCERT", value = module.database_trust.file },
    { name = "ZITADEL_DATABASE_POSTGRES_ADMIN_EXISTINGDATABASE", value = local.zitadel.database },
    # Login V2 (its own container, below) is the login (upstream deploy/compose/docker-compose.yml). Forced only as a new
    # instance's default: the configuration names each app's login version and then lifts it (identity-zitadel
    # zitadel_instance_features.login), so the member app reaches the product's own sign-in pages.
    { name = "ZITADEL_DEFAULTINSTANCE_FEATURES_LOGINV2_REQUIRED", value = "true" },
    { name = "ZITADEL_OIDC_DEFAULTLOGINURLV2", value = "${local.identity_service.login_path}/login?authRequest=" },
    { name = "ZITADEL_OIDC_DEFAULTLOGOUTURLV2", value = "${local.identity_service.login_path}/logout?post_logout_redirect=" },
    # Its lines as JSON, so CloudWatch reads a request's duration as a number (the metric filters below). No source
    # line on each, as before. loginName and username are the only attributes that name a person (v4.23.2's source).
    { name = "ZITADEL_INSTRUMENTATION_LOG_FORMAT", value = "json" },
    { name = "ZITADEL_INSTRUMENTATION_LOG_ADDSOURCE", value = "false" },
    { name = "ZITADEL_INSTRUMENTATION_LOG_MASK_KEYS", value = "loginName,username" },
    # Its older logger, which the mask does not reach: for each mail it warns that the text has no footer, and writes the
    # mail's arguments with it, the address and the reset code included (v4.23.2 internal/i18n/translator.go).
    { name = "ZITADEL_LOG_LEVEL", value = "error" },
    # The stored passwords it opens, beside the kind it makes: all are off by default, and a kind it does not know refuses
    # its owner. Both stay on, so a sign-in works before and after the kind it makes changes, and after a roll
    # back.
    { name = "ZITADEL_SYSTEMDEFAULTS_PASSWORDHASHER_VERIFIERS", value = "bcrypt,argon2" },
    # The old login made its members' passwords as argon2id at 7 MiB, 5, 1, which OWASP holds equal to its other least
    # settings; Zitadel refuses to import one under 8 MiB by default (v4.23.2 cmd/defaults.yaml). A sign-in does not ask
    # it (passwap v0.12.1 argon2.go: Verify), so it goes after the last import.
    { name = "ZITADEL_SYSTEMDEFAULTS_PASSWORDHASHER_LIMITS_ARGON2_MINMEMORY", value = "7168" },
    # New passwords, and an older one at its next sign-in, are stored as argon2id at OWASP's least (19 MiB, 2, 1).
    { name = "ZITADEL_SYSTEMDEFAULTS_PASSWORDHASHER_HASHER_ALGORITHM", value = "argon2id" },
    { name = "ZITADEL_SYSTEMDEFAULTS_PASSWORDHASHER_HASHER_MEMORY", value = "19456" },
    { name = "ZITADEL_SYSTEMDEFAULTS_PASSWORDHASHER_HASHER_TIME", value = "2" },
    { name = "ZITADEL_SYSTEMDEFAULTS_PASSWORDHASHER_HASHER_THREADS", value = "1" },
    # Go collects its garbage before the task's 1 GiB, which the login pages and the tunnel share.
    { name = "GOMEMLIMIT", value = "600MiB" },
    { name = "ZITADEL_SAML_DEFAULTLOGINURLV2", value = "${local.identity_service.login_path}/login?samlRequest=" },
  ]
  # A migration may build an index for longer than the login's statement_timeout (identity-bootstrap.sql). The value is
  # libpq's options, taken as is into Zitadel's connection string: no space in it.
  zitadel_migrates = [{ name = "ZITADEL_DATABASE_POSTGRES_OPTIONS", value = "-cstatement_timeout=0" }]
  zitadel_secrets = [
    { name = "ZITADEL_MASTERKEY", valueFrom = "${aws_secretsmanager_secret.identity_masterkey.arn}:masterkey::" },
    { name = "ZITADEL_DATABASE_POSTGRES_USER_PASSWORD", valueFrom = "${data.aws_secretsmanager_secret.identity_database.arn}:zitadel::" },
    { name = "ZITADEL_DATABASE_POSTGRES_ADMIN_PASSWORD", valueFrom = "${data.aws_secretsmanager_secret.identity_database.arn}:zitadel::" },
  ]
}

resource "aws_cloudwatch_log_group" "identity" {
  name              = local.identity_service.log_group
  retention_in_days = local.contract.logs.retention_days
}

# Zitadel's request lines as metrics (contract identity.service.request_alarms). A plain HTTP request carries a status;
# a call of its API carries a code, a name over Connect and gRPC's number over gRPC: unknown, deadline exceeded,
# internal, unavailable and data loss are the server's faults, the rest the caller's. The duration is in nanoseconds,
# as Go writes it; the REST gateway's line says 0, and the call it makes has a line of its own.
locals {
  identity_request_metrics = {
    RequestNanoseconds = { value = "$.duration", when = "$.duration > 0" }
    ServerFaults = { value = "1", when = join(" || ", concat(
      ["$.status >= 500"],
      [for name in ["unknown", "deadline_exceeded", "internal", "unavailable", "data_loss"] : "$.code = \"${name}\""],
      [for number in [2, 4, 13, 14, 15] : "$.code = ${number}"],
    )) }
  }
  identity_request_alarms = {
    slow = {
      metric = "RequestNanoseconds", statistic = null, percentile = "p90", threshold = local.identity_service.request_alarms.slow_seconds * 1000000000
      why    = "answered its slowest tenth of requests in more than ${local.identity_service.request_alarms.slow_seconds} s"
    }
    faults = {
      metric = "ServerFaults", statistic = "Sum", percentile = null, threshold = local.identity_service.request_alarms.faults
      why    = "answered ${local.identity_service.request_alarms.faults} or more requests with a server fault"
    }
  }
}

resource "aws_cloudwatch_log_metric_filter" "identity_requests" {
  for_each       = local.identity_request_metrics
  name           = "${local.identity_service.name}-${each.key}"
  log_group_name = aws_cloudwatch_log_group.identity.name
  pattern        = "{ $.msg = \"request served\" && (${each.value.when}) }"
  metric_transformation {
    namespace = "${local.project}/identity"
    name      = each.key
    value     = each.value.value
  }
}

resource "aws_cloudwatch_metric_alarm" "identity_requests" {
  for_each            = local.identity_request_alarms
  alarm_name          = "${local.identity_service.name}-requests-${each.key}"
  alarm_description   = "Zitadel ${each.value.why} in each of ${local.identity_service.request_alarms.periods} periods of ${local.identity_service.request_alarms.period_seconds} s: its lines in ${aws_cloudwatch_log_group.identity.name} (msg \"request served\") name the paths."
  namespace           = "${local.project}/identity"
  metric_name         = aws_cloudwatch_log_metric_filter.identity_requests[each.value.metric].metric_transformation[0].name
  statistic           = each.value.statistic
  extended_statistic  = each.value.percentile
  period              = local.identity_service.request_alarms.period_seconds
  evaluation_periods  = local.identity_service.request_alarms.periods
  datapoints_to_alarm = local.identity_service.request_alarms.periods
  threshold           = each.value.threshold
  comparison_operator = "GreaterThanOrEqualToThreshold"
  treat_missing_data  = "notBreaching"
}

# The master key encrypts Zitadel's secrets in its database; it can never change once the instance exists (Zitadel's
# docs, Configure). This stack made the value once and can make no other: were it lost, Zitadel would start on a new one
# without an error and read none of its secrets. A lost value is put back from its copy by hand; a restored database is
# opened with it every month (restore-validation.tf).
resource "aws_secretsmanager_secret" "identity_masterkey" {
  name        = local.identity.secrets.masterkey
  description = "Zitadel's master key (32 characters). Never re-versioned: the instance's data is encrypted with it."
}

removed {
  from = aws_secretsmanager_secret_version.identity_masterkey
  lifecycle {
    destroy = false
  }
}

# The owner's first password: setup gives it to the instance's first human user once, and the first sign-in replaces
# it (PASSWORDCHANGEREQUIRED). Every kind of character, as Zitadel's default password policy asks.
resource "aws_secretsmanager_secret" "identity_owner" {
  name        = local.identity.secrets.owner
  description = "The first password of Zitadel's owner account (${local.zitadel.owner_username}); replaced at the first sign-in."
}

ephemeral "aws_secretsmanager_random_password" "identity_owner" {
  password_length            = 24
  require_each_included_type = true
  exclude_characters         = "\"'\\`$"
}

resource "aws_secretsmanager_secret_version" "identity_owner" {
  secret_id                = aws_secretsmanager_secret.identity_owner.id
  secret_string_wo         = jsonencode({ username = local.zitadel.owner_username, password = ephemeral.aws_secretsmanager_random_password.identity_owner.random_password })
  secret_string_wo_version = 1
}

# `admin` (the Terraform zitadel provider's machine user) and `login` (Login V2's client): setup writes the first two on
# the instance's first run, and each configuration run the current ones (infra/identity-zitadel, tokens). This stack
# keeps no value of it.
resource "aws_secretsmanager_secret" "identity_tokens" {
  name        = local.identity.secrets.tokens
  description = "Zitadel's first tokens (admin: the Terraform provider's machine user; login: Login V2's client), written by the identity setup task, then by each configuration run."
}

# What signs the login page's session cookies. Without it the page signs with its token, and each new token would sign
# every browser out (v4.23.2 apps/login session-cookie-signature.ts).
resource "aws_secretsmanager_secret" "identity_login_cookie" {
  name        = local.identity.secrets.login_cookie
  description = "The key of the login page's session cookies. A new one: raise the version; every browser signs in again."
}

ephemeral "aws_secretsmanager_random_password" "identity_login_cookie" {
  password_length     = 48
  exclude_punctuation = true
}

resource "aws_secretsmanager_secret_version" "identity_login_cookie" {
  secret_id                = aws_secretsmanager_secret.identity_login_cookie.id
  secret_string_wo         = ephemeral.aws_secretsmanager_random_password.identity_login_cookie.random_password
  secret_string_wo_version = 1
}

# The tunnel's token: infra/identity-edge owns the secret and writes it.
data "aws_secretsmanager_secret" "identity_tunnel" {
  name = local.identity.tunnel_secret
}

# The roles of the identity tasks. Execution: pull, write their logs, inject their secrets. The setup task's own role
# stores the first tokens; the service's own role opens ECS Exec (staff reach Zitadel's console and APIs through it).
locals {
  identity_execution_secrets = {
    setup   = [aws_secretsmanager_secret.identity_masterkey.arn, data.aws_secretsmanager_secret.identity_database.arn, aws_secretsmanager_secret.identity_owner.arn]
    migrate = [data.aws_db_instance.platform.master_user_secret[0].secret_arn, data.aws_secretsmanager_secret.identity_database.arn]
    service = [aws_secretsmanager_secret.identity_masterkey.arn, data.aws_secretsmanager_secret.identity_database.arn, aws_secretsmanager_secret.identity_tokens.arn, aws_secretsmanager_secret.identity_login_cookie.arn, data.aws_secretsmanager_secret.identity_tunnel.arn]
    config  = [aws_secretsmanager_secret.identity_masterkey.arn, data.aws_secretsmanager_secret.identity_database.arn, aws_secretsmanager_secret.identity_tokens.arn, data.aws_secretsmanager_secret.identity_config.arn, "${local.identity_smtp_secret}-*", aws_secretsmanager_secret.identity_member_idps.arn, aws_secretsmanager_secret.identity_staff_owner.arn, aws_secretsmanager_secret.identity_synthetic["load_members"].arn, aws_secretsmanager_secret.identity_synthetic["owner_trial"].arn]
    # The erasure run's Zitadel task (privacy.tf): its Zitadel's and the admin token.
    erase = [aws_secretsmanager_secret.identity_masterkey.arn, data.aws_secretsmanager_secret.identity_database.arn, aws_secretsmanager_secret.identity_tokens.arn]
    # The old Gongzzang members' import task (member-import.tf): its Zitadel's, the import machine user's token, the
    # import's database role, the restored copy's address and the tax office's key (an old business's standing). No
    # admin token.
    member_import = [aws_secretsmanager_secret.identity_masterkey.arn, data.aws_secretsmanager_secret.identity_database.arn, aws_secretsmanager_secret.identity_member_import.arn, data.aws_secretsmanager_secret.foundation_member_import.arn, aws_secretsmanager_secret.member_import_source.arn, aws_secretsmanager_secret.source[local.contract.member_api.business_registry_key].arn]
  }
}

resource "aws_iam_role" "identity_execution" {
  # The tasks by name only: a role reaches no secret but through its policy below.
  for_each             = toset(local.identity_runs ? ["setup", "migrate", "service", "config", "erase", "member_import"] : [])
  name                 = "${local.project}-identity-${each.key}-execution"
  assume_role_policy   = data.aws_iam_policy_document.ecs_tasks_assume.json
  permissions_boundary = local.workload_boundary
}

resource "aws_iam_role_policy_attachment" "identity_execution" {
  for_each   = aws_iam_role.identity_execution
  role       = each.value.name
  policy_arn = "arn:aws:iam::aws:policy/service-role/AmazonECSTaskExecutionRolePolicy"
}

data "aws_iam_policy_document" "identity_execution" {
  for_each = local.identity_runs ? local.identity_execution_secrets : {}
  statement {
    sid       = "InjectItsSecrets"
    actions   = ["secretsmanager:GetSecretValue"]
    resources = each.value
  }
  # The service's sign-in proof reads the web apps it walks (identity_sign_in_walk).
  dynamic "statement" {
    for_each = each.key == "service" ? [aws_ssm_parameter.identity_sign_in_probe.arn] : []
    content {
      sid       = "InjectTheSignInApps"
      actions   = ["ssm:GetParameters"]
      resources = [statement.value]
    }
  }
}

resource "aws_iam_role_policy" "identity_execution" {
  for_each = aws_iam_role.identity_execution
  name     = "identity-${each.key}"
  role     = each.value.id
  policy   = data.aws_iam_policy_document.identity_execution[each.key].json
}

resource "aws_iam_role" "identity_setup" {
  name                 = "${local.project}-identity-setup"
  assume_role_policy   = data.aws_iam_policy_document.ecs_tasks_assume.json
  permissions_boundary = local.workload_boundary

  lifecycle {
    enabled = local.identity_runs
  }
}

data "aws_iam_policy_document" "identity_setup" {
  statement {
    sid       = "StoreTheFirstTokens"
    actions   = ["secretsmanager:PutSecretValue"]
    resources = [aws_secretsmanager_secret.identity_tokens.arn]
  }
}

resource "aws_iam_role_policy" "identity_setup" {
  name   = "identity-setup"
  role   = aws_iam_role.identity_setup.id
  policy = data.aws_iam_policy_document.identity_setup.json

  lifecycle {
    enabled = local.identity_runs
  }
}

resource "aws_iam_role" "identity_service" {
  name                 = "${local.project}-identity"
  assume_role_policy   = data.aws_iam_policy_document.ecs_tasks_assume.json
  permissions_boundary = local.workload_boundary

  lifecycle {
    enabled = local.identity_runs
  }
}

data "aws_iam_policy_document" "identity_service" {
  statement {
    sid = "EcsExec"
    actions = [
      "ssmmessages:CreateControlChannel",
      "ssmmessages:CreateDataChannel",
      "ssmmessages:OpenControlChannel",
      "ssmmessages:OpenDataChannel",
    ]
    resources = ["*"]
  }
}

resource "aws_iam_role_policy" "identity_service" {
  name   = "identity"
  role   = aws_iam_role.identity_service.id
  policy = data.aws_iam_policy_document.identity_service.json

  lifecycle {
    enabled = local.identity_runs
  }
}

# Zitadel's setup (see the top): init, setup, then the first tokens into their secret. Each step after the one before
# exited 0; only the last is essential (ECS: SUCCESS cannot be the condition on an essential container).
resource "aws_ecs_task_definition" "identity_setup" {
  family                   = "${local.project}-identity-setup"
  requires_compatibilities = ["FARGATE"]
  network_mode             = "awsvpc"
  cpu                      = local.identity_service.one_off_size.cpu
  memory                   = local.identity_service.one_off_size.memory
  execution_role_arn       = aws_iam_role.identity_execution["setup"].arn
  task_role_arn            = aws_iam_role.identity_setup.arn
  runtime_platform {
    cpu_architecture        = "ARM64"
    operating_system_family = "LINUX"
  }
  volume {
    name = "tokens"
  }
  volume {
    name = module.database_trust.volume
  }
  container_definitions = jsonencode([
    merge(module.database_trust.container, { logConfiguration = local.identity_logs }),
    {
      name             = "init"
      image            = local.identity_images.zitadel
      essential        = false
      command          = ["init"]
      dependsOn        = [module.database_trust.after]
      mountPoints      = [module.database_trust.mount]
      environment      = concat(local.zitadel_environment, local.zitadel_migrates)
      secrets          = local.zitadel_secrets
      logConfiguration = local.identity_logs
    },
    {
      name      = "setup"
      image     = local.identity_images.zitadel
      essential = false
      # The task's volume belongs to root; setup writes the tokens there.
      user      = "0"
      command   = ["setup", "--masterkeyFromEnv", "--tlsMode", "external", "--init-projections=true"]
      dependsOn = [{ containerName = "init", condition = "SUCCESS" }]
      environment = concat(local.zitadel_environment, local.zitadel_migrates, [
        { name = "ZITADEL_FIRSTINSTANCE_ORG_NAME", value = local.zitadel.org },
        { name = "ZITADEL_FIRSTINSTANCE_ORG_HUMAN_USERNAME", value = local.zitadel.owner_username },
        { name = "ZITADEL_FIRSTINSTANCE_ORG_HUMAN_PASSWORDCHANGEREQUIRED", value = "true" },
        { name = "ZITADEL_FIRSTINSTANCE_ORG_MACHINE_MACHINE_USERNAME", value = local.zitadel.machine_username },
        { name = "ZITADEL_FIRSTINSTANCE_ORG_MACHINE_MACHINE_NAME", value = local.zitadel.machine_username },
        { name = "ZITADEL_FIRSTINSTANCE_ORG_MACHINE_PAT_EXPIRATIONDATE", value = local.zitadel.admin_token_expires },
        { name = "ZITADEL_FIRSTINSTANCE_PATPATH", value = "/tokens/admin" },
        { name = "ZITADEL_FIRSTINSTANCE_ORG_LOGINCLIENT_MACHINE_USERNAME", value = local.zitadel.login_client_username },
        { name = "ZITADEL_FIRSTINSTANCE_ORG_LOGINCLIENT_MACHINE_NAME", value = local.zitadel.login_client_username },
        { name = "ZITADEL_FIRSTINSTANCE_ORG_LOGINCLIENT_PAT_EXPIRATIONDATE", value = local.zitadel.login_token_expires },
        { name = "ZITADEL_FIRSTINSTANCE_LOGINCLIENTPATPATH", value = "/tokens/login" },
      ])
      secrets = concat(local.zitadel_secrets, [
        { name = "ZITADEL_FIRSTINSTANCE_ORG_HUMAN_PASSWORD", valueFrom = "${aws_secretsmanager_secret.identity_owner.arn}:password::" },
      ])
      mountPoints      = [{ sourceVolume = "tokens", containerPath = "/tokens" }, module.database_trust.mount]
      logConfiguration = local.identity_logs
    },
    {
      # Both tokens or neither: setup writes them only when it created the instance. The value never reaches a log or
      # a command line (the JSON is built in a file the secret is read from).
      name       = "store"
      image      = local.identity_images.aws_cli
      essential  = true
      entryPoint = ["/bin/sh", "-c"]
      command = [join(" ", [
        "set -eu; cd /tokens;",
        "if [ ! -e admin ] && [ ! -e login ]; then echo 'identity setup: the instance existed, no new tokens'; exit 0; fi;",
        "if [ ! -s admin ] || [ ! -s login ]; then echo 'identity setup: one token is missing' >&2; exit 1; fi;",
        "printf '{\"admin\":\"%s\",\"login\":\"%s\"}' \"$(tr -d '\\n' < admin)\" \"$(tr -d '\\n' < login)\" > tokens.json;",
        "aws secretsmanager put-secret-value --region \"$REGION\" --secret-id \"$TOKENS_SECRET\" --secret-string file:///tokens/tokens.json --query VersionId --output text > /dev/null;",
        "rm -f admin login tokens.json; echo 'identity setup: stored the first tokens'",
      ])]
      environment = [
        { name = "REGION", value = local.contract.region },
        { name = "TOKENS_SECRET", value = aws_secretsmanager_secret.identity_tokens.arn },
      ]
      dependsOn        = [{ containerName = "setup", condition = "SUCCESS" }]
      mountPoints      = [{ sourceVolume = "tokens", containerPath = "/tokens" }]
      logConfiguration = local.identity_logs
    },
  ])
  depends_on = [aws_secretsmanager_secret_version.identity_owner]

  lifecycle {
    enabled = local.identity_runs
  }
}

locals {
  # The identity migrate task's steps in order (e2e/run.sh takes the same): the
  # access list (as the master), the migrations and the runtime grants (as the migrator), the role check (as the
  # master). `migrate` is the identity image's migrator.
  identity_migrate_steps = [
    {
      name = "open"
      user = local.database.master_username
      sql  = join("\n", [file("${path.module}/identity-migrate-open.sql"), file("${local.identity_platform}/infra/compose/normalize-identity-database-acl.sql")])
      args = ""
    },
    { name = "migrate", user = local.identity.database.migrator, sql = null, args = "" },
    {
      name = "grants"
      user = local.identity.database.migrator
      sql  = file("${local.identity_platform}/infra/compose/grant-identity-runtime-access.sql")
      args = "--set identity_api_role=${local.identity.database.api} --set identity_provisioner_role=${local.identity.database.provisioner}"
    },
    {
      name = "finalize"
      user = local.database.master_username
      sql  = file("${local.identity_platform}/infra/compose/finalize-identity.sql")
      args = ""
    },
  ]
}

resource "aws_ecs_task_definition" "identity_migrate" {
  family                   = "${local.project}-identity-migrate"
  requires_compatibilities = ["FARGATE"]
  network_mode             = "awsvpc"
  cpu                      = local.contract.ecs.one_off_task_size.cpu
  memory                   = local.contract.ecs.one_off_task_size.memory
  execution_role_arn       = aws_iam_role.identity_execution["migrate"].arn
  runtime_platform {
    cpu_architecture        = "ARM64"
    operating_system_family = "LINUX"
  }
  volume {
    name = module.database_trust.volume
  }
  container_definitions = jsonencode(concat([merge(module.database_trust.container, { logConfiguration = local.identity_logs })], [for index, step in local.identity_migrate_steps : {
    name       = step.name
    image      = step.sql == null ? var.identity_image : local.postgres_image
    essential  = index == length(local.identity_migrate_steps) - 1
    entryPoint = ["/bin/sh", "-c"]
    # The migrator reads one database URL (platforms/identity-platform/tools/identity-database-migrator); its password
    # is alphanumeric, so it stands in the URL as it is.
    command = [step.sql == null
      ? "export IDENTITY_MIGRATOR_DATABASE_URL=\"postgres://$PGUSER:$PGPASSWORD@$PGHOST:$PGPORT/$PGDATABASE?sslmode=verify-full\" && exec /usr/local/bin/identity-database-migrator"
    : "printf '%s' \"$STEP_SQL\" | psql --no-psqlrc --set ON_ERROR_STOP=1 ${step.args} --file -"]
    environment = concat(local.database_address, [
      { name = "PGUSER", value = step.user },
      { name = "PGDATABASE", value = local.identity.database.name },
    ], step.sql == null ? [] : [{ name = "STEP_SQL", value = step.sql }])
    secrets = [
      { name = "PGPASSWORD", valueFrom = step.user == local.database.master_username ? local.master_password : "${data.aws_secretsmanager_secret.identity_database.arn}:migrator::" },
    ]
    logConfiguration = local.identity_logs
    dependsOn        = [index == 0 ? module.database_trust.after : { containerName = local.identity_migrate_steps[index - 1].name, condition = "SUCCESS" }]
    mountPoints      = [module.database_trust.mount]
  }]))

  lifecycle {
    enabled = local.identity_runs
  }
}

resource "terraform_data" "identity_setup" {
  triggers_replace = {
    definition = aws_ecs_task_definition.identity_setup.revision
  }
  provisioner "local-exec" {
    interpreter = ["bash"]
    command     = "${path.module}/../aws-base/pre-deploy.sh"
    environment = merge(local.identity_run_environment, { TASK_DEFINITION = "${aws_ecs_task_definition.identity_setup.family}:${aws_ecs_task_definition.identity_setup.revision}" })
  }
  depends_on = [aws_iam_role_policy.identity_setup, aws_iam_role_policy.identity_execution]

  lifecycle {
    enabled = local.identity_runs
  }
}

resource "terraform_data" "identity_migrate" {
  triggers_replace = {
    definition = aws_ecs_task_definition.identity_migrate.revision
  }
  provisioner "local-exec" {
    interpreter = ["bash"]
    command     = "${path.module}/../aws-base/pre-deploy.sh"
    environment = merge(local.identity_run_environment, { TASK_DEFINITION = "${aws_ecs_task_definition.identity_migrate.family}:${aws_ecs_task_definition.identity_migrate.revision}" })
  }
  depends_on = [aws_iam_role_policy.identity_execution]

  lifecycle {
    enabled = local.identity_runs
  }
}

locals {
  identity_run_environment = {
    REGION         = local.contract.region
    CLUSTER        = aws_ecs_cluster.platform.name
    SUBNETS        = join(",", local.egress_subnets)
    SECURITY_GROUP = data.aws_security_group.tasks.id
    WAIT_MINUTES   = tostring(local.database.one_off_wait_minutes)
  }
}

# The copy's own sign-in, walked before its tunnel opens (cloudflared waits for its SUCCESS): each web app's authorize
# at this copy's Zitadel, under the issuer's name, must redirect into Login V2 (an authRequest) and this copy's Login
# must answer that page 200, following its own redirects, as the edge probe's sign-in walks the public issuer
# (edge-probe/handler.py sign_in). A copy that fails never takes traffic: the task stops and the deployment circuit
# breaker puts the service back on the last definition that came up. The apps are the identity configuration's
# (identity-sign-in-probe), read at the task's start.
locals {
  identity_sign_in_walk = <<-EOT
    const http = require("http");
    const issuer = process.env.ISSUER, loginPath = process.env.LOGIN_PATH;
    const apps = JSON.parse(process.env.APPS || "{}");
    const get = (port, path) => new Promise((resolve, reject) => {
      const request = http.get({ host: "127.0.0.1", port, path, timeout: 10000,
        headers: { Host: issuer, "X-Forwarded-Proto": "https", "User-Agent": "perfectory-sign-in-proof" } }, (response) => {
        response.resume();
        resolve([response.statusCode, response.headers.location || ""]);
      });
      request.on("timeout", () => request.destroy(new Error("no answer in 10 s")));
      request.on("error", reject);
    });
    const onIssuer = (location) => { const url = new URL(location, "https://" + issuer); return url.host === issuer ? url : null; };
    (async () => {
      if (Object.keys(apps).length === 0) throw new Error("no web app to walk");
      for (const [name, app] of Object.entries(apps)) {
        const query = new URLSearchParams({ response_type: "code", scope: "openid", client_id: app.client_id || "",
          redirect_uri: app.redirect_uri || "", code_challenge: "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM", code_challenge_method: "S256" });
        let [status, location] = await get(process.env.ZITADEL_PORT, "/oauth/v2/authorize?" + query);
        if (![302, 303].includes(status) || !location.includes("authRequest=")) throw new Error(name + ": authorize answered " + status + ", not a redirect into the login page");
        // A member app signs in on the product's own pages (its login base, off the issuer), not in this task: Zitadel
        // must send the browser there, as the edge probe holds it (edge-probe/handler.py sign_in).
        const login = app.login || "";
        if (login && new URL(login).host !== issuer) {
          if (!location.startsWith(login + "/login?")) throw new Error(name + ": authorize sent the browser to " + location.split("?")[0] + ", not " + login + "/login");
          console.log("sign-in proof: " + name + " hands the sign-in to its own login page");
          continue;
        }
        let url = onIssuer(location);
        if (!url) throw new Error(name + ": authorize redirected off the issuer");
        for (let hop = 0; hop < 5; hop++) {
          if (!url || !url.pathname.startsWith(loginPath)) throw new Error(name + ": the login moved off its own path");
          [status, location] = await get(process.env.LOGIN_PORT, url.pathname + url.search);
          if (![301, 302, 303, 307, 308].includes(status)) break;
          url = onIssuer(location);
        }
        if (status !== 200) throw new Error(name + ": the login page answered " + status + ", not 200");
        console.log("sign-in proof: " + name + " reaches this copy's login page");
      }
    })().catch((error) => { console.error("FAIL sign-in proof: " + error.message); process.exit(1); });
  EOT
}

# The service's task: Zitadel, what passes its word to the member service, Login V2 (which calls Zitadel in the task under
# the issuer's name), the sign-in proof and cloudflared.
resource "aws_ecs_task_definition" "identity" {
  family                   = local.identity_service.name
  skip_destroy             = true # scripts/deploy/service_back.py runs it again
  requires_compatibilities = ["FARGATE"]
  network_mode             = "awsvpc"
  cpu                      = local.identity_service.size.cpu
  memory                   = local.identity_service.size.memory
  execution_role_arn       = aws_iam_role.identity_execution["service"].arn
  task_role_arn            = aws_iam_role.identity_service.arn
  runtime_platform {
    cpu_architecture        = "ARM64"
    operating_system_family = "LINUX"
  }
  volume {
    name = module.database_trust.volume
  }
  container_definitions = jsonencode([
    merge(module.database_trust.container, { logConfiguration = local.identity_logs }),
    {
      # Passes what Zitadel tells of its sign-in pages to the member service (contract identity.hosted_sign_in). Stopped after
      # Zitadel, which looks at nothing typed there without it.
      name       = "hosted-sign-in"
      image      = local.identity_images.caddy
      essential  = true
      entryPoint = ["/bin/sh", "-c"]
      command    = ["printf '%s' \"$CADDYFILE\" > /tmp/Caddyfile && exec caddy run --config /tmp/Caddyfile --adapter caddyfile"]
      environment = [
        { name = "CADDYFILE", value = file("${path.module}/hosted-sign-in.caddy") },
        { name = "ADDRESS", value = local.identity.hosted_sign_in.address },
        { name = "PORT", value = tostring(local.identity.hosted_sign_in.port) },
        { name = "WITHIN", value = "${local.identity.hosted_sign_in.within_seconds}s" },
        { name = "MEMBER_API", value = local.internal_urls["member_api"] },
      ]
      linuxParameters = { initProcessEnabled = true }
      # Itself alone: a member service that is away for a moment does not take the sign-in along.
      healthCheck      = merge(local.health_check, { command = ["CMD", "wget", "-q", "-O", "/dev/null", "http://${local.identity.hosted_sign_in.address}:${local.identity.hosted_sign_in.port}/healthz"] })
      logConfiguration = local.identity_logs
    },
    {
      # Listens on every interface at ZITADEL_PORT: v4 has no listen address setting (`zitadel start --help`: --port
      # only), so the port is what is named.
      name            = "zitadel"
      image           = local.identity_images.zitadel
      essential       = true
      command         = ["start", "--masterkeyFromEnv", "--tlsMode", "external"]
      environment     = local.zitadel_environment
      secrets         = local.zitadel_secrets
      dependsOn       = [module.database_trust.after, { containerName = "hosted-sign-in", condition = "START" }]
      mountPoints     = [module.database_trust.mount]
      linuxParameters = { initProcessEnabled = true }
      # The login's health check asks it: its image holds the one program, and starting that to ask took 0.33 seconds of CPU
      # each time (2026-12-31), more than the rest of what an idle Zitadel uses.
      logConfiguration = local.identity_logs
    },
    {
      name      = "login"
      image     = local.identity_images.login
      essential = true
      environment = [
        { name = "ZITADEL_API_URL", value = "http://localhost:${local.identity_service.zitadel_port}" },
        { name = "NEXT_PUBLIC_BASE_PATH", value = local.identity_service.login_path },
        { name = "PORT", value = tostring(local.identity_service.login_port) },
        # The image's own listen address (all interfaces, IPv6 and IPv4). Fargate sets HOSTNAME to the task's name, and
        # Next.js then listens on that address only: the health check's localhost was refused and the task never left
        # PENDING (first apply, 2026-12-08).
        { name = "HOSTNAME", value = "::" },
        # Longer than cloudflared keeps a quiet connection (90 seconds), as our own webs' images: one closed under a write is
        # answered 502.
        { name = "KEEP_ALIVE_TIMEOUT", value = "125000" },
        { name = "CUSTOM_REQUEST_HEADERS", value = "Host:${local.identity_issuer.host},X-Forwarded-Proto:https" },
        # Each sign-in writes the person's login name twice: an info line, and console.log, which has no switch of its own
        # (v4.23.2 apps/login/src/lib/actions). Warnings and errors stay.
        { name = "LOG_LEVEL", value = "warn" },
        # It stays while the other services may still hold this task's address: Zitadel, which they ask, is asked to stop only
        # once this has (dependsOn), and from then on it answers nothing new. Next.js' own handling would end it at once.
        { name = "NEXT_MANUAL_SIG_HANDLE", value = "true" },
        { name = "NODE_OPTIONS", value = "--import=data:text/javascript,console.log=()=>{};process.on('SIGTERM',()=>setTimeout(process.exit,${local.still_asked_seconds * 1000}))" },
      ]
      secrets = [
        { name = "ZITADEL_SERVICE_USER_TOKEN", valueFrom = "${aws_secretsmanager_secret.identity_tokens.arn}:login::" },
        { name = "ZITADEL_SESSION_COOKIE_SECRET", valueFrom = aws_secretsmanager_secret.identity_login_cookie.arn },
      ]
      # Stopped before Zitadel, which it calls. It comes up without one and is unhealthy until Zitadel answers.
      dependsOn       = [{ containerName = "zitadel", condition = "START" }]
      linuxParameters = { initProcessEnabled = true }
      # Both: /ready asks Zitadel's /debug/ready, which asks the database (v4.23.2 apps/login/src/app/ready/route.ts; the
      # image's own health check asks it as well). By the image's wget: its healthcheck.mjs starts a Node for each question,
      # sixty times the CPU. A copy is replaced only after 180 seconds of it, so a database that is away for a moment does
      # not take the service along.
      healthCheck      = merge(local.health_check, { command = local.health_commands["login"], interval = 20, timeout = 10, startPeriod = 120, retries = 9 })
      logConfiguration = local.identity_logs
    },
    {
      # Exits 0 once every web app reaches this copy's login page (identity_sign_in_walk); not essential, so its exit
      # is what cloudflared waits for (ECS: SUCCESS cannot be the condition on an essential container).
      name       = "sign-in-proof"
      image      = local.identity_images.login
      essential  = false
      entryPoint = ["/usr/local/bin/node"]
      command    = ["-e", local.identity_sign_in_walk]
      environment = [
        { name = "ISSUER", value = local.identity_issuer.host },
        { name = "LOGIN_PATH", value = local.identity_service.login_path },
        { name = "LOGIN_PORT", value = tostring(local.identity_service.login_port) },
        { name = "ZITADEL_PORT", value = tostring(local.identity_service.zitadel_port) },
      ]
      secrets          = [{ name = "APPS", valueFrom = aws_ssm_parameter.identity_sign_in_probe.arn }]
      dependsOn        = [{ containerName = "login", condition = "HEALTHY" }]
      logConfiguration = local.identity_logs
    },
    {
      name      = "cloudflared"
      image     = local.identity_images.cloudflared
      essential = true
      command   = ["tunnel", "--no-autoupdate", "run"]
      # Its metrics listener: the loopback, named (its default is 0.0.0.0:20241 on the task's interface).
      environment = local.tunnel_environment
      secrets     = [{ name = "TUNNEL_TOKEN", valueFrom = data.aws_secretsmanager_secret.identity_tunnel.arn }]
      # The proof alone lets it start. ECS asks a container to stop once those that depend on it directly have, so naming Login
      # too keeps Login until this has let go of its visitors.
      dependsOn = [{ containerName = "sign-in-proof", condition = "SUCCESS" }, { containerName = "login", condition = "HEALTHY" }]
      # Healthy only while the tunnel holds a connection to Cloudflare's edge: `cloudflared tunnel ready` asks the metrics
      # listener's /ready, which answers 200 once a connection is registered (cloudflared 2026.12.2
      # cmd/cloudflared/tunnel/subcommands.go readyCommand). Without it the service was 1/1 with the tunnel unproven
      # (2026-12-08: the task ran for hours while cloudflared could not reach the edge), so the apply's steady state now
      # means the tunnel is up. The image is distroless: the binary by its path (the image's Dockerfile).
      healthCheck      = merge(local.health_check, { command = ["CMD", "/usr/local/bin/cloudflared", "tunnel", "--metrics", local.tunnel_metrics, "ready"], startPeriod = 30 })
      logConfiguration = local.identity_logs
    },
  ])

  lifecycle {
    enabled = local.identity_runs
  }
}

resource "aws_ecs_service" "identity" {
  name                               = local.identity_service.name
  cluster                            = aws_ecs_cluster.platform.id
  task_definition                    = aws_ecs_task_definition.identity.arn
  desired_count                      = local.identity_service.scaling.min_tasks
  launch_type                        = local.identity_service.capacity_provider == "FARGATE" ? "FARGATE" : null
  platform_version                   = "LATEST"
  enable_execute_command             = true
  propagate_tags                     = "SERVICE"
  deployment_minimum_healthy_percent = 100
  deployment_maximum_percent         = 200
  deployment_circuit_breaker {
    enable   = local.deployment_circuit_breaker.enable
    rollback = local.deployment_circuit_breaker.rollback
  }
  dynamic "capacity_provider_strategy" {
    for_each = local.identity_service.capacity_provider == "FARGATE" ? [] : [local.identity_service.capacity_provider]
    content {
      capacity_provider = capacity_provider_strategy.value
      weight            = 1
    }
  }
  network_configuration {
    # Two copies or more take two zones (a zone that fails leaves the sign-in the other); one sits in the databases' zone.
    subnets          = local.identity_service.scaling.min_tasks > 1 ? [for subnet in data.aws_subnet.private : subnet.id] : local.egress_subnets
    security_groups  = [data.aws_security_group.tasks.id, aws_security_group.identity.id, aws_security_group.identity_mail.id]
    assign_public_ip = false
  }
  # The callers' private name for Zitadel's port (identity-internal.tf).
  service_registries {
    registry_arn = aws_service_discovery_service.zitadel.arn
  }
  # A green apply means the new task runs (see the Dagster services).
  wait_for_steady_state = true
  force_new_deployment  = true
  # A new configuration's results (identity-config.tf) reach the task at its next start.
  triggers = {
    database_password = local.database.password_versions.identity_database
    configuration     = local.identity_configuration
  }
  depends_on = [terraform_data.identity_setup, terraform_data.identity_migrate, terraform_data.identity_config, aws_iam_role_policy.identity_service, aws_secretsmanager_secret_version.identity_login_cookie]
  # It starts at its scaling's minimum; then Application Auto Scaling sets the count within the contract's bounds
  # (autoscaling.tf), so no apply resets it.
  lifecycle {
    enabled        = local.identity_runs
    ignore_changes = [desired_count]
  }
}

# Every web app's sign-in walked at the public issuer (identity-zitadel console_sign_in_proof), once the service runs
# its new definition: the configuration's own run leaves the walk out, so a service the walk would fail is never kept
# from the update that fixes it (2026-12-21). The configuration's definition runs again with PROOF_ONLY=1: its own
# Zitadel and OpenTofu apply that one resource, and store writes nothing. A failed walk fails the apply and puts the
# service back on the definition it ran before (scripts/deploy/service_back.py); a walk that could not run only fails it.
resource "terraform_data" "identity_sign_in_proof" {
  triggers_replace = [aws_ecs_service.identity.task_definition, terraform_data.identity_config.id]
  provisioner "local-exec" {
    interpreter = ["bash", "-c"]
    command     = "\"${path.module}/../aws-base/pre-deploy.sh\" || { walk=$?; if [ \"$walk\" = 2 ]; then python3 \"${path.module}/../../../../scripts/deploy/service_back.py\" --since \"$APPLY_BEGAN\" \"$SERVICE\"; fi; exit \"$walk\"; }"
    environment = merge(local.identity_run_environment, {
      SERVICE         = aws_ecs_service.identity.name
      TASK_DEFINITION = "${aws_ecs_task_definition.identity_config.family}:${aws_ecs_task_definition.identity_config.revision}"
      SECURITY_GROUP  = join(",", [data.aws_security_group.tasks.id, aws_security_group.identity_mail.id])
      OVERRIDES       = jsonencode({ containerOverrides = [for name in ["apply", "store"] : { name = name, environment = [{ name = "PROOF_ONLY", value = "1" }] }] })
    })
  }
  depends_on = [aws_ecs_service.identity]

  lifecycle {
    enabled = local.identity_runs && var.identity_config_image != null
  }
}
