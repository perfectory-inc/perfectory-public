# What infra/aws-base made and this stack uses, found by the name the contract gives it. The base is applied first
# (contract ci.stack_inputs.after), its database steps with it, so what starts here starts on a migrated database.

data "aws_vpc" "platform" {
  tags = { Name = local.project }
}

data "aws_subnet" "public" {
  for_each          = local.contract.network.public_subnets
  vpc_id            = data.aws_vpc.platform.id
  availability_zone = each.key
  tags              = { tier = "public" }
}

data "aws_subnet" "private" {
  for_each          = local.contract.network.private_subnets
  vpc_id            = data.aws_vpc.platform.id
  availability_zone = each.key
  tags              = { tier = "private" }
}

data "aws_service_discovery_dns_namespace" "platform" {
  name = local.dagster.namespace
  type = "DNS_PRIVATE"
}

data "aws_security_group" "tasks" {
  vpc_id = data.aws_vpc.platform.id
  name   = "${local.project}-tasks"
}

data "aws_security_group" "restore_drill" {
  vpc_id = data.aws_vpc.platform.id
  name   = "${local.project}-restore-drill"
}

data "aws_db_instance" "platform" {
  db_instance_identifier = local.database.identifier
}

data "aws_s3_bucket" "audit" {
  bucket = local.contract.audit.bucket
}

data "aws_sns_topic" "alarms" {
  name = local.contract.alarms.topic
}

data "aws_iam_role" "alarm_ok" {
  name = "${local.contract.alarms.topic}-ok"
}

data "aws_iam_role" "alarm_relay" {
  name = "${local.contract.alarms.topic}-relay"
}

data "aws_secretsmanager_secret" "dagster_database" {
  name = local.database.app_secret
}

data "aws_secretsmanager_secret" "foundation_broker_roster" {
  name = local.foundation.broker_roster_secret
}

data "aws_secretsmanager_secret" "foundation_erasure" {
  name = local.foundation.erasure_secret
}

data "aws_secretsmanager_secret" "foundation_listing" {
  name = local.foundation.listing_secret
}

data "aws_secretsmanager_secret" "foundation_listing_holder" {
  name = local.foundation.listing_holder_secret
}

data "aws_secretsmanager_secret" "foundation_listing_import" {
  name = local.foundation.listing_import_secret
}

data "aws_secretsmanager_secret" "foundation_member" {
  name = local.foundation.member_secret
}

data "aws_secretsmanager_secret" "foundation_member_import" {
  name = local.foundation.member_import_secret
}

data "aws_secretsmanager_secret" "foundation_operator_requests" {
  name = local.foundation.operator_requests_secret
}

data "aws_secretsmanager_secret" "foundation_publisher" {
  name = local.foundation.publisher_secret
}

data "aws_secretsmanager_secret" "foundation_reader" {
  name = local.foundation.reader_secret
}

data "aws_secretsmanager_secret" "foundation_runtime" {
  name = local.foundation.runtime_secret
}

data "aws_secretsmanager_secret" "foundation_staff" {
  name = local.foundation.staff_secret
}

data "aws_secretsmanager_secret" "identity_config" {
  name = local.identity.secrets.config
}

data "aws_secretsmanager_secret" "identity_database" {
  name = local.identity.secrets.database
}

locals {
  foundation = local.database.foundation
  # The private subnet of the NAT's zone, which is the databases' zone too (contract network.egress.nat.zone): every task
  # that is not a service runs here (the daemon, so every run and the tasks a run starts; the checks; the rollout's one-off
  # tasks), so what it reads from R2 and the registries leaves through the NAT, and what it asks the databases, without
  # crossing a zone (contract network.egress.runs_zone_reason). So does every service of one copy (2026-12-19 cost plan):
  # what it asks the databases and the other services crosses no zone either; identity takes two zones from two copies.
  egress_subnets = [data.aws_subnet.private[local.contract.network.egress.nat.zone].id]
  # What a one-off task on the database is given: psql's image, the text its bootstrap SQL starts with, the instance's
  # address, the master's password, its log, and how pre-deploy.sh runs it.
  postgres_image    = "${local.contract.images.repository}@${local.versions.container_images["postgres:17-alpine"]}"
  role_password_sql = file("${path.module}/../aws-base/role-password.sql")
  master_password   = "${data.aws_db_instance.platform.master_user_secret[0].secret_arn}:password::"
  database_address = concat([
    { name = "PGHOST", value = data.aws_db_instance.platform.address },
    { name = "PGPORT", value = tostring(data.aws_db_instance.platform.port) },
  ], module.database_trust.environment)
  one_off_logs = {
    logDriver = "awslogs"
    options = {
      awslogs-group  = aws_cloudwatch_log_group.dagster.name
      awslogs-region = local.contract.region
    }
  }
  one_off_run_environment = {
    REGION         = local.contract.region
    CLUSTER        = aws_ecs_cluster.platform.name
    SUBNETS        = join(",", local.egress_subnets)
    SECURITY_GROUP = data.aws_security_group.tasks.id
    WAIT_MINUTES   = tostring(local.database.one_off_wait_minutes)
  }
}

# The database proves it is ours before a step gives it a password.
module "database_trust" {
  source = "../database-trust"
  image  = local.postgres_image
}
