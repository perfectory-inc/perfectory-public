# Gongzzang on the platform account (owner 2026-12-19, decision 8; contract gongzzang_app and database.gongzzang_app): its own
# database in the platform RDS, and one task of two containers:
#   web          the Next server: sessions and rate windows as the login
#                gongzzang_web; it asks the platform's services by their names inside the VPC (internal-apis.tf).
#   cloudflared  the tunnel infra/identity-edge makes for the public hostname, healthy only while connected.
# In come the tunnel and the load balancer (load-balancer.tf), by the door its service.json names. The database's logins are one
# generated secret; the values only the owner has (contract gongzzang_app.placed) are another, which this stack names
# and never writes.

locals {
  gongzzang          = local.contract.gongzzang_app
  gongzzang_service  = jsondecode(file("${path.module}/../../../../products/gongzzang/apps/web/service.json"))
  gongzzang_calls    = jsondecode(file("${path.module}/../../../../products/gongzzang/apps/web/calls.json"))
  gongzzang_database = local.database.gongzzang_app
  # The member application the web signs in through: its results key is <name>_client_id (infra/identity-zitadel
  # results), and its first redirect URI the web's callback, on the product's public hostname.
  gongzzang_callback = one([for app in jsondecode(file("${local.identity_platform}/config/member-applications.v1.json")).applications :
  app.redirect_uris[0] if app.name == trimsuffix(local.gongzzang.client_result, "_client_id")])
  # Every generated value, one key each: the two logins' passwords.
  gongzzang_generated = ["migrator", "web"]
  gongzzang_secret    = aws_secretsmanager_secret.gongzzang.arn
  gongzzang_placed    = aws_secretsmanager_secret.gongzzang_placed.arn
  gongzzang_db_url    = "postgres://${local.gongzzang_database.logins.web}@${data.aws_db_instance.platform.address}:${data.aws_db_instance.platform.port}/${local.gongzzang_database.name}"
}

resource "aws_secretsmanager_secret" "gongzzang" {
  name        = local.gongzzang_database.secret
  description = "Gongzzang's database logins' passwords (migrator, web); generated here."
}

ephemeral "aws_secretsmanager_random_password" "gongzzang" {
  for_each            = toset(local.gongzzang_generated)
  password_length     = 48
  exclude_punctuation = true
}

# A new set: raise its number in the contract (database.password_versions) and apply. The rollout sets it on the database
# (gongzzang_migrate), then the service starts again with it.
resource "aws_secretsmanager_secret_version" "gongzzang" {
  secret_id = aws_secretsmanager_secret.gongzzang.id
  secret_string_wo = jsonencode({
    for key in local.gongzzang_generated : key => ephemeral.aws_secretsmanager_random_password.gongzzang[key].random_password
  })
  secret_string_wo_version = local.database.password_versions.gongzzang
}

# The values only the owner has (contract gongzzang_app.placed), one key each, put once by the owner as a source's key
# (collect.tf): this stack writes no version. Until it holds them the task does not start.
resource "aws_secretsmanager_secret" "gongzzang_placed" {
  name        = local.gongzzang.placed_secret
  description = "Gongzzang's values put by the owner (${join(", ", values(local.gongzzang.placed))}); never written by the stack."
}

# The tunnel's secret, which infra/identity-edge makes, by its full ARN, as the member task names its (member-api.tf):
# ECS reads a bare name as an SSM parameter (12-20: the task failed to start on ssm:GetParameters).
data "aws_secretsmanager_secret" "gongzzang_tunnel" {
  name = local.gongzzang.tunnel_secret
}

locals {
  gongzzang_issuer = "${local.identity_issuer.scheme}://${local.identity_issuer.host}"
}

# Our load test's token, in its source slot (contract gongzzang_app.load_token_source; collect.tf): the load role reads
# it, the task gets it. A new version only needs the task to start again.
ephemeral "aws_secretsmanager_random_password" "gongzzang_load_token" {
  password_length     = 40
  exclude_punctuation = true
}

resource "aws_secretsmanager_secret_version" "gongzzang_load_token" {
  secret_id                = aws_secretsmanager_secret.source[local.gongzzang.load_token_source].id
  secret_string_wo         = ephemeral.aws_secretsmanager_random_password.gongzzang_load_token.random_password
  secret_string_wo_version = 1
}

# The service: everything one of ours has is its module's (../service), and the web's own service.json says the rest.
module "gongzzang" {
  source            = "../service"
  name              = "gongzzang"
  next              = true
  service           = local.gongzzang_service
  platform          = local.service_platform
  group_description = "Gongzzang task: the tunnel out, nothing in"
  image             = var.gongzzang_web_image
  # The image has bash and no curl. robots.txt answers 200 with no session; / is a redirect.
  health = local.health_commands["gongzzang-web"]
  database = {
    url      = "${local.gongzzang_db_url}?sslmode=verify-full&sslrootcert=${module.database_trust.file}&application_name=gongzzang-web"
    password = "${local.gongzzang_secret}:web::"
  }
  # The database's certificate roots, which the image has not.
  beside = { volume = module.database_trust.volume, containers = [module.database_trust.container], mount = module.database_trust.mount, after = module.database_trust.after }
  # Each by its private name (internal-apis.tf), for the sign-in steps and what the pages read and write
  # (lib/platform/server.ts); one with a dot is a host outside.
  calls = { for called in local.gongzzang_calls : called => local.internal_urls[replace(called, "-", "_")] if !strcontains(called, ".") }
  environment = {
    AWS_REGION           = local.contract.region
    ZITADEL_ISSUER       = local.gongzzang_issuer
    ZITADEL_REDIRECT_URI = local.gongzzang_callback
    # Who asks: the Seoul front names each visitor's address in it (infra/cdn).
    VIEWER_ADDRESS_HEADER = jsondecode(file("${path.module}/../../config/r2-connections.contract.json")).visitor_rate_limit.viewer_address_header
    # Which image it is, so a screen's fault in the log names its release (apps/web lib/fault-line.ts).
    WEB_RELEASE = substr(split(":", var.gongzzang_web_image)[1], 0, 12)
    # Shown to customers only while their mail is received (inquiries.tf).
    INQUIRY_ADDRESS = local.inquiry_receiving ? local.inquiry.address : ""
  }
  secrets = {
    ZITADEL_AUDIENCE = "${aws_secretsmanager_secret.identity_results.arn}:gongzzang_app_audience::"
    # Our load test's token (contract gongzzang_app.load_token_source): a request carrying it skips the rate limits.
    GONGZZANG_LOAD_TOKEN = aws_secretsmanager_secret.source[local.gongzzang.load_token_source].arn
    # Its bearer on the member API's sign-in routes when its role's token is not taken (member-api.tf member_sign_in_caller).
    FOUNDATION_PLATFORM_MEMBER_SIGN_IN_CALLER = aws_secretsmanager_secret.member_sign_in_caller.arn
    ZITADEL_CLIENT_ID                         = "${aws_secretsmanager_secret.identity_results.arn}:${local.gongzzang.client_result}::"
    ZITADEL_CLIENT_SECRET                     = "${aws_secretsmanager_secret.identity_results.arn}:${trimsuffix(local.gongzzang.client_result, "_id")}_secret::"
    # The members' organization the sign-in asks for (contract identity.member_login).
    ZITADEL_ORGANIZATION_ID = "${aws_secretsmanager_secret.identity_results.arn}:member_org_id::"
    NAVER_MAPS_CLIENT_ID    = "${local.gongzzang_placed}:${local.gongzzang.placed.NAVER_MAPS_CLIENT_ID}::"
  }
  tunnel     = { image = local.identity_images.cloudflared, token = data.aws_secretsmanager_secret.gongzzang_tunnel.arn }
  door       = module.doors.services["gongzzang"]
  restart_on = { database_password = local.database.password_versions.gongzzang }
  # The identity configuration writes the results' <service>_audience its task reads; it runs first, and so does the
  # database's rollout.
  after = [terraform_data.identity_config.id, terraform_data.gongzzang_migrate.id, aws_iam_role_policy.member_caller]
}

# Where each stood before the module; they go in a later deployment.
moved {
  from = aws_cloudwatch_log_group.gongzzang
  to   = module.gongzzang.aws_cloudwatch_log_group.this
}

moved {
  from = aws_iam_role.gongzzang
  to   = module.gongzzang.aws_iam_role.task
}

moved {
  from = aws_iam_role.gongzzang_execution
  to   = module.gongzzang.aws_iam_role.execution
}

moved {
  from = aws_iam_role_policy_attachment.gongzzang_execution
  to   = module.gongzzang.aws_iam_role_policy_attachment.execution
}

moved {
  from = aws_iam_role_policy.gongzzang_execution
  to   = module.gongzzang.aws_iam_role_policy.execution
}

moved {
  from = aws_security_group.gongzzang
  to   = module.gongzzang.aws_security_group.this
}

moved {
  from = aws_vpc_security_group_egress_rule.gongzzang_tunnel
  to   = module.gongzzang.aws_vpc_security_group_egress_rule.tunnel
}

moved {
  from = aws_ecs_task_definition.gongzzang[0]
  to   = module.gongzzang.aws_ecs_task_definition.this
}

moved {
  from = aws_ecs_service.gongzzang[0]
  to   = module.gongzzang.aws_ecs_service.this
}

# The database's rollout, one one-off task of three steps in order, each after the one before exited 0 (as the
# platform's migrate task, infra/aws-base foundation-database.tf):
#   bootstrap   the master, on `postgres`: the logins, their passwords and the database (gongzzang-bootstrap.sql).
#   open        the master, on the database: the migrator's CREATE on the schema its tables fill.
#   tables      the migrator: the web's tables (packages/web-session/session.sql, products/gongzzang/apps/web/db/limits.sql)
#               and the web's rights on them.
locals {
  gongzzang_steps = [
    { name = "bootstrap", user = local.database.master_username, database = "postgres", sql = "${local.role_password_sql}${file("${path.module}/gongzzang-bootstrap.sql")}" },
    { name = "open", user = local.database.master_username, database = local.gongzzang_database.name, sql = "GRANT USAGE, CREATE ON SCHEMA public TO ${local.gongzzang_database.logins.migrator};" },
    { name = "tables", user = local.gongzzang_database.logins.migrator, database = local.gongzzang_database.name, sql = "${file("${path.module}/../../../../packages/web-session/session.sql")}${file("${path.module}/../../../../products/gongzzang/apps/web/db/limits.sql")}${file("${path.module}/gongzzang-grants-aws.sql")}" },
  ]
  gongzzang_logins = { for login, name in local.gongzzang_database.logins : "${upper(login)}_PASSWORD" => login }
}

# What the rollout may inject: the master's steps' password and its own logins'.
resource "aws_iam_role" "gongzzang_migrate_execution" {
  name                 = "${local.project}-database-gongzzang-execution"
  assume_role_policy   = data.aws_iam_policy_document.ecs_tasks_assume.json
  permissions_boundary = local.workload_boundary
}

data "aws_iam_policy_document" "gongzzang_migrate_execution" {
  statement {
    sid       = "WriteItsLogs"
    actions   = ["logs:CreateLogStream", "logs:PutLogEvents"]
    resources = ["${aws_cloudwatch_log_group.dagster.arn}:log-stream:database-gongzzang/*"]
  }
  statement {
    sid       = "InjectItsPasswords"
    actions   = ["secretsmanager:GetSecretValue"]
    resources = [data.aws_db_instance.platform.master_user_secret[0].secret_arn, aws_secretsmanager_secret.gongzzang.arn]
  }
}

resource "aws_iam_role_policy" "gongzzang_migrate_execution" {
  name   = "database-gongzzang"
  role   = aws_iam_role.gongzzang_migrate_execution.id
  policy = data.aws_iam_policy_document.gongzzang_migrate_execution.json
}

resource "aws_ecs_task_definition" "gongzzang_migrate" {
  family                   = local.gongzzang.task.migrate_family
  requires_compatibilities = ["FARGATE"]
  network_mode             = "awsvpc"
  cpu                      = local.contract.ecs.one_off_task_size.cpu
  memory                   = local.contract.ecs.one_off_task_size.memory
  execution_role_arn       = aws_iam_role.gongzzang_migrate_execution.arn
  runtime_platform {
    cpu_architecture        = "ARM64"
    operating_system_family = "LINUX"
  }
  volume {
    name = module.database_trust.volume
  }
  container_definitions = jsonencode(concat([merge(module.database_trust.container, {
    logConfiguration = merge(local.one_off_logs, {
      options = merge(local.one_off_logs.options, { awslogs-stream-prefix = "database-gongzzang" })
    })
    })], [for index, step in local.gongzzang_steps : {
    name       = step.name
    image      = local.postgres_image
    essential  = index == length(local.gongzzang_steps) - 1
    entryPoint = ["/bin/sh", "-c"]
    command    = ["printf '%s' \"$STEP_SQL\" | psql --no-psqlrc --set ON_ERROR_STOP=1 --set db_name=${local.gongzzang_database.name} --file -"]
    environment = concat(local.database_address, [
      { name = "PGUSER", value = step.user },
      { name = "PGDATABASE", value = step.database },
      { name = "STEP_SQL", value = step.sql },
    ])
    secrets = concat(
      [{ name = "PGPASSWORD", valueFrom = step.user == local.database.master_username ? local.master_password : "${local.gongzzang_secret}:migrator::" }],
      step.name == "bootstrap" ? [for env, login in local.gongzzang_logins : { name = env, valueFrom = "${local.gongzzang_secret}:${login}::" }] : [],
    )
    logConfiguration = merge(local.one_off_logs, {
      options = merge(local.one_off_logs.options, { awslogs-stream-prefix = "database-gongzzang" })
    })
    dependsOn   = [index == 0 ? module.database_trust.after : { containerName = local.gongzzang_steps[index - 1].name, condition = "SUCCESS" }]
    mountPoints = [module.database_trust.mount]
  }]))
  depends_on = [aws_secretsmanager_secret_version.gongzzang]
}

# Replacing it runs it, as the platform's migrate step (pre-deploy.sh); a failed one stays tainted and the next apply runs it again.
resource "terraform_data" "gongzzang_migrate" {
  triggers_replace = {
    definition = aws_ecs_task_definition.gongzzang_migrate.revision
    passwords  = aws_secretsmanager_secret_version.gongzzang.secret_string_wo_version
  }
  provisioner "local-exec" {
    interpreter = ["bash"]
    command     = "${path.module}/../aws-base/pre-deploy.sh"
    environment = merge(local.one_off_run_environment, {
      TASK_DEFINITION = "${aws_ecs_task_definition.gongzzang_migrate.family}:${aws_ecs_task_definition.gongzzang_migrate.revision}"
    })
  }
}

# A member's sign-in, walked once every service it goes through runs its new definition: a member who has not verified who
# they are signs in at the public site, the member service and the listing service each answer that verification is asked
# first, and the sign-out leaves nothing the old cookie opens (the load task's gongzzang_smoke, orchestration/load
# services.js signInMember, asksToVerify, signOutMember). On 2026-12-22 the issuer's name moved and every member's token
# was refused while each service was healthy and a visitor's reads answered; nothing before this asked as a member does. A
# failed read fails the apply and moves nothing back: which of the services is at fault is not known here.
resource "terraform_data" "gongzzang_sign_in_proof" {
  triggers_replace = [
    module.gongzzang.service.task_definition, module.listing_api.service.task_definition,
    aws_ecs_service.member_api.task_definition, aws_ecs_service.identity.task_definition, terraform_data.identity_config.id,
  ]
  provisioner "local-exec" {
    interpreter = ["bash"]
    command     = "${path.module}/../aws-base/pre-deploy.sh"
    environment = merge(local.identity_run_environment, {
      TASK_DEFINITION = "${aws_ecs_task_definition.load.family}:${aws_ecs_task_definition.load.revision}"
      SECURITY_GROUP  = aws_security_group.load.id
      OVERRIDES = jsonencode({
        cpu = tostring(local.load_sizes.gongzzang_smoke.cpu), memory = tostring(local.load_sizes.gongzzang_smoke.memory)
        containerOverrides = [{
          name = local.contract.checks.container, command = [local.contract.checks.load.name, jsonencode({ scenario = "gongzzang_smoke" })]
        }]
      })
    })
  }
  depends_on = [terraform_data.identity_sign_in_proof]
}

# What broke on a visitor's screen (contract alarms.screen_faults): the web writes one line of JSON a fault.
locals {
  screen_faults = local.contract.alarms.screen_faults
}

resource "aws_cloudwatch_log_metric_filter" "screen_faults" {
  for_each       = local.screen_faults.alarms
  name           = "${local.project}-gongzzang-${replace(each.key, "_", "-")}"
  log_group_name = module.gongzzang.log_group
  pattern        = "{ $.event = \"${local.screen_faults.event}\" && (${join(" || ", [for kind in each.value : "$.kind = \"${kind}\""])}) }"
  metric_transformation {
    namespace = "${local.project}/screen-faults"
    name      = each.key
    value     = "1"
  }
}

resource "aws_cloudwatch_metric_alarm" "screen_faults" {
  for_each            = local.screen_faults.alarms
  alarm_name          = "${local.project}-gongzzang-${replace(each.key, "_", "-")}"
  alarm_description   = "${local.screen_faults.threshold} or more visitors' screens said ${join(" or ", each.value)} within ${local.screen_faults.period_seconds} s: read the lines in ${module.gongzzang.log_group} (prod-check logs-query, ${local.screen_faults.event}). OK means no more of them, not that it was mended."
  namespace           = "${local.project}/screen-faults"
  metric_name         = aws_cloudwatch_log_metric_filter.screen_faults[each.key].metric_transformation[0].name
  statistic           = "Sum"
  period              = local.screen_faults.period_seconds
  evaluation_periods  = 1
  threshold           = local.screen_faults.threshold
  comparison_operator = "GreaterThanOrEqualToThreshold"
  treat_missing_data  = "notBreaching"
}
