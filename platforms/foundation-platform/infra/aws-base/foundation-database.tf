# The Bronze ledger's place on RDS: a database `foundation` on
# the Dagster instance with the data host's schema, made by the same sqlx migrations (foundation-migrate,
# from the release's arm64 runtime image), empty until a collector moves in (A2). Its migrator and its
# runtime role have their own secrets, written write-only like Dagster's. The one-off tasks that make and
# migrate it, and the rollout steps that run them before the service moves, are below.

variable "runtime_image" {
  description = "The release's AWS runtime image: foundation-migrate runs from it. A rollout takes it from the same commit as dagster_image."
  type        = string
  validation {
    condition     = can(regex("^${local.image_registry}runtime:[0-9a-f]{20}$", var.runtime_image))
    error_message = "The image is this account's private registry's own, by the tag that hashes what it is made of (scripts/deploy/images.py)."
  }
}

locals {
  foundation = local.database.foundation
  identity   = local.contract.identity
  # The bootstrap task's environment names for the database secret's keys (identity-bootstrap.sql reads them).
  identity_database_passwords = {
    zitadel     = "ZITADEL_PASSWORD"
    migrator    = "IDENTITY_MIGRATOR_PASSWORD"
    api         = "IDENTITY_API_PASSWORD"
    provisioner = "IDENTITY_PROVISIONER_PASSWORD"
  }
  # Read first by every bootstrap that sets passwords.
  role_password_sql = file("${path.module}/role-password.sql")
}

# The migrator owns the schema (DDL in every rollout); the runtime role reads and writes rows, which is
# what a collector does from A2 (infra/compose/grant-foundation-runtime.sql). A new password: raise the
# version and apply; the rollout's bootstrap sets it.
resource "aws_secretsmanager_secret" "foundation_migrator" {
  name        = local.foundation.migrator_secret
  description = "The foundation database's migrator (schema owner; not the RDS master user)."
}

ephemeral "aws_secretsmanager_random_password" "foundation_migrator" {
  password_length     = 40
  exclude_punctuation = true
}

resource "aws_secretsmanager_secret_version" "foundation_migrator" {
  secret_id = aws_secretsmanager_secret.foundation_migrator.id
  secret_string_wo = jsonencode({
    engine   = "postgres"
    host     = aws_db_instance.platform.address
    port     = aws_db_instance.platform.port
    dbname   = local.foundation.name
    username = local.foundation.migrator_username
    password = ephemeral.aws_secretsmanager_random_password.foundation_migrator.random_password
  })
  secret_string_wo_version = 1
}

resource "aws_secretsmanager_secret" "foundation_runtime" {
  provider    = aws.shared
  name        = local.foundation.runtime_secret
  description = "The foundation database's runtime role (rows only)."
}

ephemeral "aws_secretsmanager_random_password" "foundation_runtime" {
  password_length     = 40
  exclude_punctuation = true
}

resource "aws_secretsmanager_secret" "foundation_audit_importer" {
  provider    = aws.shared
  name        = local.foundation.audit_importer_secret
  description = "The foundation database's audit writer: audit.append only."
}

ephemeral "aws_secretsmanager_random_password" "foundation_audit_importer" {
  password_length     = 40
  exclude_punctuation = true
}

resource "aws_secretsmanager_secret_version" "foundation_audit_importer" {
  secret_id = aws_secretsmanager_secret.foundation_audit_importer.id
  secret_string_wo = jsonencode({
    engine   = "postgres"
    host     = aws_db_instance.platform.address
    port     = aws_db_instance.platform.port
    dbname   = local.foundation.name
    username = local.foundation.audit_importer_username
    password = ephemeral.aws_secretsmanager_random_password.foundation_audit_importer.random_password
  })
  secret_string_wo_version = 1
}

resource "aws_secretsmanager_secret_version" "foundation_runtime" {
  secret_id = aws_secretsmanager_secret.foundation_runtime.id
  secret_string_wo = jsonencode({
    engine   = "postgres"
    host     = aws_db_instance.platform.address
    port     = aws_db_instance.platform.port
    dbname   = local.foundation.name
    username = local.foundation.runtime_username
    password = ephemeral.aws_secretsmanager_random_password.foundation_runtime.random_password
  })
  secret_string_wo_version = 1
}

# The publisher role: the runtime role's rights and, alone, the
# publication revisions' INSERT (foundation-runtime-grants-aws.sql). The tile lanes connect as it.
resource "aws_secretsmanager_secret" "foundation_publisher" {
  provider    = aws.shared
  name        = local.foundation.publisher_secret
  description = "The foundation database's publisher role (the runtime role's rows and the publication revisions)."
}

ephemeral "aws_secretsmanager_random_password" "foundation_publisher" {
  password_length     = 40
  exclude_punctuation = true
}

resource "aws_secretsmanager_secret_version" "foundation_publisher" {
  secret_id = aws_secretsmanager_secret.foundation_publisher.id
  secret_string_wo = jsonencode({
    engine   = "postgres"
    host     = aws_db_instance.platform.address
    port     = aws_db_instance.platform.port
    dbname   = local.foundation.name
    username = local.foundation.publisher_username
    password = ephemeral.aws_secretsmanager_random_password.foundation_publisher.random_password
  })
  secret_string_wo_version = 1
}

# The loads' (contract database.foundation.reader_*): read what the collectors landed, and write nothing here
# (infra/compose/grant-foundation-runtime.sql).
resource "aws_secretsmanager_secret" "foundation_reader" {
  name        = local.foundation.reader_secret
  description = "The foundation database's reader role (reads the ledger of what the sources gave)."
}

ephemeral "aws_secretsmanager_random_password" "foundation_reader" {
  password_length     = 40
  exclude_punctuation = true
}

resource "aws_secretsmanager_secret_version" "foundation_reader" {
  secret_id = aws_secretsmanager_secret.foundation_reader.id
  secret_string_wo = jsonencode({
    engine   = "postgres"
    host     = aws_db_instance.platform.address
    port     = aws_db_instance.platform.port
    dbname   = local.foundation.name
    username = local.foundation.reader_username
    password = ephemeral.aws_secretsmanager_random_password.foundation_reader.random_password
  })
  secret_string_wo_version = 1
}

# The AWS staff task's foundation-api (contract database.foundation.staff_*): the
# runtime role's rights and alone the operator ledger's INSERT. Only the staff task's execution role injects it.
resource "aws_secretsmanager_secret" "foundation_staff" {
  provider    = aws.shared
  name        = local.foundation.staff_secret
  description = "The foundation database's staff console role (the runtime role's rows and the operator ledger's requests)."
}

ephemeral "aws_secretsmanager_random_password" "foundation_staff" {
  password_length     = 40
  exclude_punctuation = true
}

# The staff console's session login (contract staff.session_username) rides in the same secret: the same task reads both
# and the bootstrap writes both (contract secrets.rule). Version 2 took it in (coordinator 12-21).
ephemeral "aws_secretsmanager_random_password" "foundation_staff_session" {
  password_length     = 40
  exclude_punctuation = true
}

resource "aws_secretsmanager_secret_version" "foundation_staff" {
  secret_id = aws_secretsmanager_secret.foundation_staff.id
  secret_string_wo = jsonencode({
    engine           = "postgres"
    host             = aws_db_instance.platform.address
    port             = aws_db_instance.platform.port
    dbname           = local.foundation.name
    username         = local.foundation.staff_username
    password         = ephemeral.aws_secretsmanager_random_password.foundation_staff.random_password
    session_username = local.contract.staff.session_username
    session_password = ephemeral.aws_secretsmanager_random_password.foundation_staff_session.random_password
  })
  secret_string_wo_version = local.database.password_versions.foundation_staff
}

# The listing service's role (contract database.foundation.listing_*): the listing schema's reads
# alone (foundation-runtime-grants-aws.sql). Only the listing task's execution role injects it (listing-api.tf).
resource "aws_secretsmanager_secret" "foundation_listing" {
  provider    = aws.shared
  name        = local.foundation.listing_secret
  description = "The foundation database's listing service role (the listing schema only)."
}

ephemeral "aws_secretsmanager_random_password" "foundation_listing" {
  password_length     = 40
  exclude_punctuation = true
}

resource "aws_secretsmanager_secret_version" "foundation_listing" {
  secret_id = aws_secretsmanager_secret.foundation_listing.id
  secret_string_wo = jsonencode({
    engine   = "postgres"
    host     = aws_db_instance.platform.address
    port     = aws_db_instance.platform.port
    dbname   = local.foundation.name
    username = local.foundation.listing_username
    password = ephemeral.aws_secretsmanager_random_password.foundation_listing.random_password
  })
  secret_string_wo_version = 1
}

# The member service's role (contract database.foundation.member_*): the only role on the schema member
# (foundation-runtime-grants-aws.sql). Only the member task's execution role injects it (member-api.tf).
resource "aws_secretsmanager_secret" "foundation_member" {
  provider    = aws.shared
  name        = local.foundation.member_secret
  description = "The foundation database's member service role (the member schema and the broker roster only)."
}

ephemeral "aws_secretsmanager_random_password" "foundation_member" {
  password_length     = 40
  exclude_punctuation = true
}

resource "aws_secretsmanager_secret_version" "foundation_member" {
  secret_id = aws_secretsmanager_secret.foundation_member.id
  secret_string_wo = jsonencode({
    engine   = "postgres"
    host     = aws_db_instance.platform.address
    port     = aws_db_instance.platform.port
    dbname   = local.foundation.name
    username = local.foundation.member_username
    password = ephemeral.aws_secretsmanager_random_password.foundation_member.random_password
  })
  secret_string_wo_version = 1
}

# The erasure run's two roles in one secret (contract database.foundation.erasure_secret): the run alone reads them and the
# bootstrap sets both (contract secrets.rule). Each role's keys are its name's: member_erase_*, listing_eraser_*.
resource "aws_secretsmanager_secret" "foundation_erasure" {
  provider    = aws.shared
  name        = local.foundation.erasure_secret
  description = "The foundation database's two erasure roles (a left member's rows; a leaving owner's listings)."
}

ephemeral "aws_secretsmanager_random_password" "foundation_erasure" {
  for_each            = toset(["member_erase", "listing_eraser"])
  password_length     = 40
  exclude_punctuation = true
}

resource "aws_secretsmanager_secret_version" "foundation_erasure" {
  secret_id = aws_secretsmanager_secret.foundation_erasure.id
  secret_string_wo = jsonencode({
    engine                  = "postgres"
    host                    = aws_db_instance.platform.address
    port                    = aws_db_instance.platform.port
    dbname                  = local.foundation.name
    member_erase_username   = local.foundation.member_erase_username
    member_erase_password   = ephemeral.aws_secretsmanager_random_password.foundation_erasure["member_erase"].random_password
    listing_eraser_username = local.foundation.listing_eraser_username
    listing_eraser_password = ephemeral.aws_secretsmanager_random_password.foundation_erasure["listing_eraser"].random_password
  })
  secret_string_wo_version = 1
}

# The old Gongzzang members' import's role (contract database.foundation.member_import_*,
# config/gongzzang-member-import.contract.json): adds the members it maps and nothing else (foundation-runtime-grants-aws.sql).
resource "aws_secretsmanager_secret" "foundation_member_import" {
  provider    = aws.shared
  name        = local.foundation.member_import_secret
  description = "The foundation database's member import role (adds the old Gongzzang members it maps only)."
}

ephemeral "aws_secretsmanager_random_password" "foundation_member_import" {
  password_length     = 40
  exclude_punctuation = true
}

resource "aws_secretsmanager_secret_version" "foundation_member_import" {
  secret_id = aws_secretsmanager_secret.foundation_member_import.id
  secret_string_wo = jsonencode({
    engine   = "postgres"
    host     = aws_db_instance.platform.address
    port     = aws_db_instance.platform.port
    dbname   = local.foundation.name
    username = local.foundation.member_import_username
    password = ephemeral.aws_secretsmanager_random_password.foundation_member_import.random_password
  })
  secret_string_wo_version = 1
}

# The old Gongzzang listings' import's role (contract database.foundation.listing_import_*): writes listings and
# nothing else (foundation-runtime-grants-aws.sql).
resource "aws_secretsmanager_secret" "foundation_listing_import" {
  provider    = aws.shared
  name        = local.foundation.listing_import_secret
  description = "The foundation database's listing import role (writes the old Gongzzang's listings only)."
}

ephemeral "aws_secretsmanager_random_password" "foundation_listing_import" {
  password_length     = 40
  exclude_punctuation = true
}

resource "aws_secretsmanager_secret_version" "foundation_listing_import" {
  secret_id = aws_secretsmanager_secret.foundation_listing_import.id
  secret_string_wo = jsonencode({
    engine   = "postgres"
    host     = aws_db_instance.platform.address
    port     = aws_db_instance.platform.port
    dbname   = local.foundation.name
    username = local.foundation.listing_import_username
    password = ephemeral.aws_secretsmanager_random_password.foundation_listing_import.random_password
  })
  secret_string_wo_version = 1
}

# The broker roster's load (contract database.foundation.broker_roster_*): writes the member service's copy of the
# roster and where a given address is (foundation-runtime-grants-aws.sql).
resource "aws_secretsmanager_secret" "foundation_broker_roster" {
  provider    = aws.shared
  name        = local.foundation.broker_roster_secret
  description = "The foundation database's broker roster role (writes the member service's copy of the broker roster only)."
}

ephemeral "aws_secretsmanager_random_password" "foundation_broker_roster" {
  password_length     = 40
  exclude_punctuation = true
}

resource "aws_secretsmanager_secret_version" "foundation_broker_roster" {
  secret_id = aws_secretsmanager_secret.foundation_broker_roster.id
  secret_string_wo = jsonencode({
    engine   = "postgres"
    host     = aws_db_instance.platform.address
    port     = aws_db_instance.platform.port
    dbname   = local.foundation.name
    username = local.foundation.broker_roster_username
    password = ephemeral.aws_secretsmanager_random_password.foundation_broker_roster.random_password
  })
  secret_string_wo_version = 1
}

# The daily standing run's listing side (contract database.foundation.listing_holder_*): ends the listings of an
# office or business that is over, nothing else (foundation-runtime-grants-aws.sql).
resource "aws_secretsmanager_secret" "foundation_listing_holder" {
  provider    = aws.shared
  name        = local.foundation.listing_holder_secret
  description = "The foundation database's listing hold role (pauses and resumes listings by their lister's standing)."
}

ephemeral "aws_secretsmanager_random_password" "foundation_listing_holder" {
  password_length     = 40
  exclude_punctuation = true
}

resource "aws_secretsmanager_secret_version" "foundation_listing_holder" {
  secret_id = aws_secretsmanager_secret.foundation_listing_holder.id
  secret_string_wo = jsonencode({
    engine   = "postgres"
    host     = aws_db_instance.platform.address
    port     = aws_db_instance.platform.port
    dbname   = local.foundation.name
    username = local.foundation.listing_holder_username
    password = ephemeral.aws_secretsmanager_random_password.foundation_listing_holder.random_password
  })
  secret_string_wo_version = 1
}

# The code location's reader of the console's run-now requests (contract database.foundation.operator_requests_*): SELECT
# on catalog.operator_action alone. Only the code servers' execution role injects it.
resource "aws_secretsmanager_secret" "foundation_operator_requests" {
  provider    = aws.shared
  name        = local.foundation.operator_requests_secret
  description = "The foundation database's reader of the console's run-now requests (catalog.operator_action only)."
}

ephemeral "aws_secretsmanager_random_password" "foundation_operator_requests" {
  password_length     = 40
  exclude_punctuation = true
}

resource "aws_secretsmanager_secret_version" "foundation_operator_requests" {
  secret_id = aws_secretsmanager_secret.foundation_operator_requests.id
  secret_string_wo = jsonencode({
    engine   = "postgres"
    host     = aws_db_instance.platform.address
    port     = aws_db_instance.platform.port
    dbname   = local.foundation.name
    username = local.foundation.operator_requests_username
    password = ephemeral.aws_secretsmanager_random_password.foundation_operator_requests.random_password
  })
  secret_string_wo_version = 1
}

# The one-off tasks: two, each a task of its own outside the
# service, started by the rollout before the service moves, never by Dagster.
#
# - bootstrap (master): the databases' roles, their passwords, the foundation database and its schemas.
#   It runs when its own definition changes (its SQL is in it) or a password's version does, never on an
#   image change.
# - migrate: one task whose containers run in order, each only after the one before exited 0 (ECS
#   `dependsOn` SUCCESS; no start timeout, so a long migration is waited for): open (the master lets the
#   migrator create, as the data host's bootstrap does on every deploy), migrate (foundation-migrate from the
#   release's runtime image), grants (as the migrator), finalize (the master takes CREATE back and checks the
#   roles). It runs when its definition changes, which a new runtime image does. Every step is idempotent.
#
# psql comes from the version contract's postgres image, mirrored by digest into the private registry
# (scripts/deploy/images.py mirrors), never from Docker Hub. Passwords reach psql as
# environment variables it reads with \getenv, never on its command line.
locals {
  postgres_image = "${local.image_mirrors}@${local.versions.container_images["postgres:17-alpine"]}"
  one_off_logs = {
    logDriver = "awslogs"
    options = {
      awslogs-group  = aws_cloudwatch_log_group.base.name
      awslogs-region = local.contract.region
    }
  }
  # What each one-off task's execution role may inject: the bootstrap sets every role's password, the
  # migrate task's steps run as the master (open, finalize) or the migrator (migrate, grants).
  one_off_secrets = {
    bootstrap = [
      aws_db_instance.platform.master_user_secret[0].secret_arn,
      aws_secretsmanager_secret.dagster_database.arn,
      aws_secretsmanager_secret.foundation_migrator.arn,
      aws_secretsmanager_secret.foundation_runtime.arn,
      aws_secretsmanager_secret.foundation_publisher.arn,
      aws_secretsmanager_secret.foundation_audit_importer.arn,
      aws_secretsmanager_secret.foundation_operator_requests.arn,
      aws_secretsmanager_secret.foundation_reader.arn,
      aws_secretsmanager_secret.foundation_staff.arn,
      aws_secretsmanager_secret.foundation_listing.arn,
      aws_secretsmanager_secret.foundation_member.arn,
      aws_secretsmanager_secret.foundation_erasure.arn,
      aws_secretsmanager_secret.foundation_member_import.arn,
      aws_secretsmanager_secret.foundation_listing_holder.arn,
      aws_secretsmanager_secret.foundation_listing_import.arn,
      aws_secretsmanager_secret.foundation_broker_roster.arn,
      aws_secretsmanager_secret.identity_database.arn,
      aws_secretsmanager_secret.identity_config.arn,
    ]
    migrate = [
      aws_db_instance.platform.master_user_secret[0].secret_arn,
      aws_secretsmanager_secret.foundation_migrator.arn,
    ]
  }
  master_password   = "${aws_db_instance.platform.master_user_secret[0].secret_arn}:password::"
  migrator_password = "${aws_secretsmanager_secret.foundation_migrator.arn}:password::"
  # Every step reaches the database the same way; a container adds its user and database.
  database_address = concat([
    { name = "PGHOST", value = aws_db_instance.platform.address },
    { name = "PGPORT", value = tostring(aws_db_instance.platform.port) },
  ], module.database_trust.environment)
}

# The database proves it is ours before a step gives it a password.
module "database_trust" {
  source = "../database-trust"
  image  = local.postgres_image
}

resource "aws_iam_role" "one_off_execution" {
  for_each             = local.one_off_secrets
  name                 = "${local.project}-database-${each.key}-execution"
  path                 = local.contract.ci.deployers.roles.base.role_paths[0]
  assume_role_policy   = data.aws_iam_policy_document.ecs_tasks_assume.json
  permissions_boundary = local.workload_boundary
}

data "aws_iam_policy_document" "one_off_execution" {
  for_each = local.one_off_secrets
  statement {
    sid       = "WriteItsLogs"
    actions   = ["logs:CreateLogStream", "logs:PutLogEvents"]
    resources = ["${aws_cloudwatch_log_group.base.arn}:log-stream:database-${each.key}/*"]
  }
  statement {
    sid       = "InjectItsPasswords"
    actions   = ["secretsmanager:GetSecretValue"]
    resources = each.value
  }
}

resource "aws_iam_role_policy" "one_off_execution" {
  for_each = local.one_off_secrets
  name     = "database-${each.key}"
  role     = aws_iam_role.one_off_execution[each.key].id
  policy   = data.aws_iam_policy_document.one_off_execution[each.key].json
}

resource "aws_ecs_task_definition" "database_bootstrap" {
  family                   = "${local.project}-database-bootstrap"
  requires_compatibilities = ["FARGATE"]
  network_mode             = "awsvpc"
  cpu                      = local.contract.ecs.one_off_task_size.cpu
  memory                   = local.contract.ecs.one_off_task_size.memory
  execution_role_arn       = aws_iam_role.one_off_execution["bootstrap"].arn
  runtime_platform {
    cpu_architecture        = "ARM64"
    operating_system_family = "LINUX"
  }
  volume {
    name = module.database_trust.volume
  }
  container_definitions = jsonencode([merge(module.database_trust.container, {
    logConfiguration = merge(local.one_off_logs, {
      options = merge(local.one_off_logs.options, { awslogs-stream-prefix = "database-bootstrap" })
    })
    }), {
    name       = "bootstrap"
    image      = local.postgres_image
    essential  = true
    entryPoint = ["sh", "-c"]
    command    = ["printf '%s' \"$BOOTSTRAP_SQL\" | psql --no-psqlrc --set app_user=\"$APP_USER\" --set db_name=\"$DB_NAME\" --file - && printf '%s' \"$FOUNDATION_BOOTSTRAP_SQL\" | psql --no-psqlrc --set db_name=\"$FOUNDATION_DB\" --file - && printf '%s' \"$IDENTITY_BOOTSTRAP_SQL\" | psql --no-psqlrc --file -"]
    environment = concat(local.database_address, [
      { name = "PGUSER", value = local.database.master_username },
      { name = "PGDATABASE", value = "postgres" },
      { name = "APP_USER", value = local.database.app_username },
      { name = "DB_NAME", value = local.database.name },
      { name = "BOOTSTRAP_SQL", value = "${local.role_password_sql}${file("${path.module}/database-bootstrap.sql")}" },
      { name = "FOUNDATION_DB", value = local.foundation.name },
      { name = "FOUNDATION_BOOTSTRAP_SQL", value = "${local.role_password_sql}${file("${path.module}/foundation-bootstrap.sql")}${file("${path.module}/../../../../packages/web-session/session.sql")}" },
      { name = "IDENTITY_BOOTSTRAP_SQL", value = "${local.role_password_sql}${file("${path.module}/identity-bootstrap.sql")}" },
    ])
    secrets = concat([
      { name = "PGPASSWORD", valueFrom = local.master_password },
      { name = "APP_PASSWORD", valueFrom = "${aws_secretsmanager_secret.dagster_database.arn}:password::" },
      { name = "MIGRATOR_PASSWORD", valueFrom = local.migrator_password },
      { name = "RUNTIME_PASSWORD", valueFrom = "${aws_secretsmanager_secret.foundation_runtime.arn}:password::" },
      { name = "PUBLISHER_PASSWORD", valueFrom = "${aws_secretsmanager_secret.foundation_publisher.arn}:password::" },
      { name = "AUDIT_IMPORTER_PASSWORD", valueFrom = "${aws_secretsmanager_secret.foundation_audit_importer.arn}:password::" },
      { name = "DAWNEER_SESSION_PASSWORD", valueFrom = "${aws_secretsmanager_secret.foundation_staff.arn}:session_password::" },
      { name = "OPERATOR_REQUESTS_PASSWORD", valueFrom = "${aws_secretsmanager_secret.foundation_operator_requests.arn}:password::" },
      { name = "READER_PASSWORD", valueFrom = "${aws_secretsmanager_secret.foundation_reader.arn}:password::" },
      { name = "STAFF_PASSWORD", valueFrom = "${aws_secretsmanager_secret.foundation_staff.arn}:password::" },
      { name = "LISTING_PASSWORD", valueFrom = "${aws_secretsmanager_secret.foundation_listing.arn}:password::" },
      { name = "MEMBER_PASSWORD", valueFrom = "${aws_secretsmanager_secret.foundation_member.arn}:password::" },
      { name = "MEMBER_ERASE_PASSWORD", valueFrom = "${aws_secretsmanager_secret.foundation_erasure.arn}:member_erase_password::" },
      { name = "MEMBER_IMPORT_PASSWORD", valueFrom = "${aws_secretsmanager_secret.foundation_member_import.arn}:password::" },
      { name = "LISTING_ERASER_PASSWORD", valueFrom = "${aws_secretsmanager_secret.foundation_erasure.arn}:listing_eraser_password::" },
      { name = "LISTING_HOLDER_PASSWORD", valueFrom = "${aws_secretsmanager_secret.foundation_listing_holder.arn}:password::" },
      { name = "LISTING_IMPORT_PASSWORD", valueFrom = "${aws_secretsmanager_secret.foundation_listing_import.arn}:password::" },
      { name = "BROKER_ROSTER_PASSWORD", valueFrom = "${aws_secretsmanager_secret.foundation_broker_roster.arn}:password::" },
      ], [
      for key, name in local.identity_database_passwords : { name = name, valueFrom = "${aws_secretsmanager_secret.identity_database.arn}:${key}::" }
      ], [
      { name = "ZITADEL_CONFIG_PASSWORD", valueFrom = "${aws_secretsmanager_secret.identity_config.arn}:database::" },
    ])
    dependsOn   = [module.database_trust.after]
    mountPoints = [module.database_trust.mount]
    logConfiguration = merge(local.one_off_logs, {
      options = merge(local.one_off_logs.options, { awslogs-stream-prefix = "database-bootstrap" })
    })
  }])
  depends_on = [
    aws_secretsmanager_secret_version.dagster_database,
    aws_secretsmanager_secret_version.foundation_migrator,
    aws_secretsmanager_secret_version.foundation_runtime,
    aws_secretsmanager_secret_version.foundation_publisher,
    aws_secretsmanager_secret_version.foundation_audit_importer,
    aws_secretsmanager_secret_version.foundation_operator_requests,
    aws_secretsmanager_secret_version.foundation_reader,
    aws_secretsmanager_secret_version.foundation_staff,
    aws_secretsmanager_secret_version.foundation_listing,
    aws_secretsmanager_secret_version.foundation_member,
    aws_secretsmanager_secret_version.foundation_erasure,
    aws_secretsmanager_secret_version.foundation_member_import,
    aws_secretsmanager_secret_version.foundation_listing_holder,
    aws_secretsmanager_secret_version.foundation_listing_import,
    aws_secretsmanager_secret_version.foundation_broker_roster,
    aws_secretsmanager_secret_version.identity_database,
    aws_secretsmanager_secret_version.identity_config,
  ]
}

locals {
  audit_copy = "s3://${aws_s3_bucket.audit.id}/${local.contract.audit.copy.prefix}"
  # The migrate task's steps in order: each after the one before exited 0; only the last is essential
  # (ECS: SUCCESS cannot be the condition on an essential container).
  migrate_steps = [
    {
      name  = "open"
      image = local.postgres_image
      user  = local.database.master_username
      sql   = file("${path.module}/foundation-migrate-open.sql")
    },
    {
      name  = "migrate"
      image = var.runtime_image
      user  = local.foundation.migrator_username
      sql   = null
    },
    {
      name  = "grants"
      image = local.postgres_image
      user  = local.foundation.migrator_username
      # The shared grants, then what the runs here write beyond them (the host's jobs write as the admin).
      sql = join("\n", [
        file("${path.module}/../compose/grant-foundation-runtime.sql"),
        file("${path.module}/foundation-runtime-grants-aws.sql"),
      ])
    },
    {
      name  = "finalize"
      image = local.postgres_image
      user  = local.database.master_username
      sql   = file("${path.module}/../compose/finalize-foundation.sql")
    },
  ]
}

# The migrate step reads the audit record's copy, to put back what a database of an earlier time has lost.
resource "aws_iam_role" "database_migrate" {
  name                 = "${local.project}-database-migrate"
  path                 = local.contract.ci.deployers.roles.base.role_paths[0]
  assume_role_policy   = data.aws_iam_policy_document.ecs_tasks_assume.json
  permissions_boundary = local.workload_boundary
}

data "aws_iam_policy_document" "database_migrate" {
  statement {
    sid       = "FindTheAuditCopy"
    actions   = ["s3:ListBucketVersions"]
    resources = [aws_s3_bucket.audit.arn]
    condition {
      test     = "StringLike"
      variable = "s3:prefix"
      values   = ["${local.contract.audit.copy.prefix}*"]
    }
  }
  statement {
    sid       = "ReadTheAuditCopy"
    actions   = ["s3:GetObject"]
    resources = ["${aws_s3_bucket.audit.arn}/${local.contract.audit.copy.prefix}*"]
  }
}

resource "aws_iam_role_policy" "database_migrate" {
  name   = "database-migrate"
  role   = aws_iam_role.database_migrate.id
  policy = data.aws_iam_policy_document.database_migrate.json
}

resource "aws_ecs_task_definition" "database_migrate" {
  family                   = "${local.project}-database-migrate"
  requires_compatibilities = ["FARGATE"]
  network_mode             = "awsvpc"
  cpu                      = local.contract.ecs.one_off_task_size.cpu
  memory                   = local.contract.ecs.one_off_task_size.memory
  execution_role_arn       = aws_iam_role.one_off_execution["migrate"].arn
  task_role_arn            = aws_iam_role.database_migrate.arn
  runtime_platform {
    cpu_architecture        = "ARM64"
    operating_system_family = "LINUX"
  }
  volume {
    name = module.database_trust.volume
  }
  container_definitions = jsonencode(concat([merge(module.database_trust.container, {
    logConfiguration = merge(local.one_off_logs, {
      options = merge(local.one_off_logs.options, { awslogs-stream-prefix = "database-migrate" })
    })
    })], [for index, step in local.migrate_steps : {
    name       = step.name
    image      = step.image
    essential  = index == length(local.migrate_steps) - 1
    entryPoint = ["/bin/sh", "-c"]
    # The migrator reads one database URL (services/foundation-api/src/bin/foundation-migrate.rs, every
    # migration of migrations/ under sqlx's lock); its password is alphanumeric, so it stands in the URL as it is.
    command = [step.sql == null
      ? "export FOUNDATION_MIGRATOR_DATABASE_URL=\"postgres://$PGUSER:$PGPASSWORD@$PGHOST:$PGPORT/$PGDATABASE?sslmode=verify-full\" && exec /usr/local/bin/foundation-migrate"
    : "printf '%s' \"$STEP_SQL\" | psql --no-psqlrc --set ON_ERROR_STOP=1 --file -"]
    environment = concat(local.database_address, [
      { name = "PGUSER", value = step.user },
      { name = "PGDATABASE", value = local.foundation.name },
      step.sql == null ? { name = "FOUNDATION_AUDIT_COPY", value = local.audit_copy } : { name = "STEP_SQL", value = step.sql },
    ])
    secrets = [
      { name = "PGPASSWORD", valueFrom = step.user == local.database.master_username ? local.master_password : local.migrator_password },
    ]
    logConfiguration = merge(local.one_off_logs, {
      options = merge(local.one_off_logs.options, { awslogs-stream-prefix = "database-migrate" })
    })
    dependsOn   = [index == 0 ? module.database_trust.after : { containerName = local.migrate_steps[index - 1].name, condition = "SUCCESS" }]
    mountPoints = [module.database_trust.mount]
  }]))
  depends_on = [aws_secretsmanager_secret_version.foundation_migrator, aws_iam_role_policy.database_migrate]
}

# The rollout's two steps before the service moves (pre-deploy.sh runs one task and waits for every container
# of it to exit 0). Replacing one runs it; a failed one stays tainted and the next apply runs it again. The
# service depends on both, so a step that fails leaves the service where it was and fails the apply.
resource "terraform_data" "database_bootstrap" {
  triggers_replace = {
    definition         = aws_ecs_task_definition.database_bootstrap.revision
    dagster_password   = aws_secretsmanager_secret_version.dagster_database.secret_string_wo_version
    migrator_password  = aws_secretsmanager_secret_version.foundation_migrator.secret_string_wo_version
    runtime_password   = aws_secretsmanager_secret_version.foundation_runtime.secret_string_wo_version
    publisher_password = aws_secretsmanager_secret_version.foundation_publisher.secret_string_wo_version
    audit_password     = aws_secretsmanager_secret_version.foundation_audit_importer.secret_string_wo_version
    requests_password  = aws_secretsmanager_secret_version.foundation_operator_requests.secret_string_wo_version
    reader_password    = aws_secretsmanager_secret_version.foundation_reader.secret_string_wo_version
    staff_password     = aws_secretsmanager_secret_version.foundation_staff.secret_string_wo_version
    listing_password   = aws_secretsmanager_secret_version.foundation_listing.secret_string_wo_version
    member_password    = aws_secretsmanager_secret_version.foundation_member.secret_string_wo_version
    erasure_password   = aws_secretsmanager_secret_version.foundation_erasure.secret_string_wo_version
    import_password    = aws_secretsmanager_secret_version.foundation_member_import.secret_string_wo_version
    holder_password    = aws_secretsmanager_secret_version.foundation_listing_holder.secret_string_wo_version
    listings_password  = aws_secretsmanager_secret_version.foundation_listing_import.secret_string_wo_version
    roster_password    = aws_secretsmanager_secret_version.foundation_broker_roster.secret_string_wo_version
    identity_password  = aws_secretsmanager_secret_version.identity_database.secret_string_wo_version
    config_password    = aws_secretsmanager_secret_version.identity_config.secret_string_wo_version
  }
  provisioner "local-exec" {
    interpreter = ["bash"]
    command     = "${path.module}/pre-deploy.sh"
    environment = local.one_off_run_environment.database_bootstrap
  }
}

resource "terraform_data" "database_migrate" {
  triggers_replace = {
    definition = aws_ecs_task_definition.database_migrate.revision
  }
  provisioner "local-exec" {
    interpreter = ["bash"]
    command     = "${path.module}/pre-deploy.sh"
    environment = local.one_off_run_environment.database_migrate
  }
  depends_on = [terraform_data.database_bootstrap]
}

locals {
  one_off_run_environment = {
    for name, task in {
      database_bootstrap = aws_ecs_task_definition.database_bootstrap
      database_migrate   = aws_ecs_task_definition.database_migrate
      } : name => {
      REGION          = local.contract.region
      CLUSTER         = aws_ecs_cluster.base.name
      SUBNETS         = join(",", local.egress_subnets)
      SECURITY_GROUP  = aws_security_group.tasks.id
      TASK_DEFINITION = "${task.family}:${task.revision}"
      WAIT_MINUTES    = tostring(local.database.one_off_wait_minutes)
    }
  }
}

output "one_off_task_definitions" {
  value = [aws_ecs_task_definition.database_bootstrap.family, aws_ecs_task_definition.database_migrate.family]
}

output "foundation_database" {
  value = local.foundation.name
}

# Every identity database login's password, one key each (local.identity_database_passwords). A new set: raise its
# number in the contract (database.password_versions) and apply; the bootstrap sets them and the service starts again.
resource "aws_secretsmanager_secret" "identity_database" {
  provider    = aws.shared
  name        = local.identity.secrets.database
  description = "The passwords of Zitadel's database login and the identity ledger's logins (not the RDS master user)."
}

ephemeral "aws_secretsmanager_random_password" "identity_database" {
  for_each            = local.identity_database_passwords
  password_length     = 40
  exclude_punctuation = true
}

resource "aws_secretsmanager_secret_version" "identity_database" {
  secret_id = aws_secretsmanager_secret.identity_database.id
  secret_string_wo = jsonencode({
    for key, _ in local.identity_database_passwords : key => ephemeral.aws_secretsmanager_random_password.identity_database[key].random_password
  })
  secret_string_wo_version = local.database.password_versions.identity_database
}

resource "aws_secretsmanager_secret" "identity_config" {
  provider    = aws.shared
  name        = local.identity.secrets.config
  description = "The Zitadel configuration's state passphrase and the password of its state database's login (${local.identity.zitadel.config_username})."
}

ephemeral "aws_secretsmanager_random_password" "identity_config" {
  for_each            = toset(["state_passphrase", "database"])
  password_length     = 40
  exclude_punctuation = true
}

# Version 1 for good: a new passphrase cannot read the state the old one wrote.
resource "aws_secretsmanager_secret_version" "identity_config" {
  secret_id = aws_secretsmanager_secret.identity_config.id
  secret_string_wo = jsonencode({
    for key in ["state_passphrase", "database"] : key => ephemeral.aws_secretsmanager_random_password.identity_config[key].random_password
  })
  secret_string_wo_version = 1
}
