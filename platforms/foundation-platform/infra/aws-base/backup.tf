# Backups and the monthly restore drill (owner 2026-12-04, W127 plan §10 Q5; W130; contract backup.reason).
#
# Any second of the last backup.point_in_time.days: each instance's own automated backups (platform-database.tf; the
# catalog's, infra/aws-lakekeeper database.tf). Daily: this AWS Backup plan's snapshot into this Region's locked vault,
# kept backup.daily.retention_days. Monthly: the same plan's snapshot, kept
# backup.monthly.delete_after_days; no copy in another Region (owner 2026-12-19). The drill:
# AWS Backup restore testing restores the vault's latest snapshot as a new instance in the database's own subnet
# group, checks its databases (restore-validation.tf) and deletes it after the validation window. A job that fails
# tells the alarm topic.
#
# AWS Backup passes one role, AWS's managed policies for backups and restores on it, under the workload boundary:
# backup.amazonaws.com assumes it for the plan's jobs, restore-testing.backup.amazonaws.com for the drill's
# (AWS Backup developer guide, "Restore testing": the role must hold AWSBackupServiceRolePolicyForRestores, and
# "Access control": a restore testing selection's role is passed to restore-testing.backup.amazonaws.com).
# Restore metadata keys: AWS Backup developer guide, "Restore testing inferred metadata" (RDS instances).

locals {
  backup = local.contract.backup
  # The catalog's database (infra/aws-lakekeeper database.tf) is backed up and drilled with the platform's: same plan,
  # same vaults, same monthly restore test. Named, not looked up, so this stack plans before that one exists.
  catalog_database     = jsondecode(file("${path.module}/../../config/lakekeeper-prod.contract.json")).databases.instance
  catalog_database_arn = "arn:aws:rds:${local.contract.region}:${local.contract.account.id}:db:${local.catalog_database.identifier}"
}

resource "aws_backup_vault" "platform" {
  name = local.backup.vault
}

# Locked in governance mode (contract backup.lock_reason): no changeable_for_days, which would make it compliance mode and
# irreversible.
resource "aws_backup_vault_lock_configuration" "platform" {
  backup_vault_name  = aws_backup_vault.platform.name
  min_retention_days = local.backup.daily.retention_days
  max_retention_days = local.backup.monthly.delete_after_days
}

data "aws_iam_policy_document" "backup_assume" {
  statement {
    actions = ["sts:AssumeRole"]
    principals {
      type        = "Service"
      identifiers = ["backup.amazonaws.com", "restore-testing.backup.amazonaws.com"]
    }
  }
}

resource "aws_iam_role" "backup" {
  name                 = "${local.project}-backup"
  assume_role_policy   = data.aws_iam_policy_document.backup_assume.json
  permissions_boundary = local.workload_boundary
}

resource "aws_iam_role_policy_attachment" "backup" {
  for_each = toset([
    "arn:aws:iam::aws:policy/service-role/AWSBackupServiceRolePolicyForBackup",
    "arn:aws:iam::aws:policy/service-role/AWSBackupServiceRolePolicyForRestores",
  ])
  role       = aws_iam_role.backup.name
  policy_arn = each.value
}

resource "aws_backup_plan" "platform" {
  name = local.backup.plan
  # On the 1st both rules start together: AWS Backup takes one copy, under the longer life.
  rule {
    rule_name                    = "daily"
    target_vault_name            = aws_backup_vault.platform.name
    schedule                     = local.backup.daily.copy_schedule
    schedule_expression_timezone = local.backup.timezone
    lifecycle {
      delete_after = local.backup.daily.retention_days
    }
  }
  rule {
    rule_name                    = "monthly"
    target_vault_name            = aws_backup_vault.platform.name
    schedule                     = local.backup.monthly.schedule
    schedule_expression_timezone = local.backup.timezone
    lifecycle {
      delete_after = local.backup.monthly.delete_after_days
    }
  }
}

resource "aws_backup_selection" "platform" {
  name         = "platform-database"
  plan_id      = aws_backup_plan.platform.id
  iam_role_arn = aws_iam_role.backup.arn
  resources    = [aws_db_instance.platform.arn]
}

resource "aws_backup_selection" "catalog" {
  name         = "catalog-database"
  plan_id      = aws_backup_plan.platform.id
  iam_role_arn = aws_iam_role.backup.arn
  resources    = [local.catalog_database_arn]
}

# A drill's restored copy holds a whole database: a group of its own, so no task reaches it (neither the platform's
# tasks, which the database's own group lets in, nor the catalog's) but the drill's content check
# (restore-validation.tf) and sign-in (restore-sign-in.tf), until it is deleted after the validation window.
resource "aws_security_group" "restore_drill" {
  provider    = aws.shared
  name        = "${local.project}-restore-drill"
  description = "A restore drill copy of a database"
  vpc_id      = aws_vpc.platform.id
}

resource "aws_backup_restore_testing_plan" "platform" {
  name                         = local.backup.restore_test.plan
  schedule_expression          = local.backup.restore_test.schedule
  schedule_expression_timezone = local.backup.timezone
  start_window_hours           = local.backup.restore_test.start_window_hours
  recovery_point_selection {
    algorithm             = "LATEST_WITHIN_WINDOW"
    include_vaults        = [aws_backup_vault.platform.arn]
    recovery_point_types  = ["SNAPSHOT"]
    selection_window_days = local.backup.restore_test.selection_window_days
  }
}

resource "aws_backup_restore_testing_selection" "platform" {
  name                      = "platform_database"
  restore_testing_plan_name = aws_backup_restore_testing_plan.platform.name
  protected_resource_type   = "RDS"
  iam_role_arn              = aws_iam_role.backup.arn
  protected_resource_arns   = [aws_db_instance.platform.arn]
  # The private network has no default VPC to fall back on, so the restore goes into the database's subnets.
  restore_metadata_overrides = {
    dbInstanceClass     = local.database.instance_class
    dbSubnetGroupName   = aws_db_subnet_group.platform.name
    vpcSecurityGroupIds = jsonencode([aws_security_group.restore_drill.id])
  }
  validation_window_hours = local.backup.restore_test.validation_window_hours
}

resource "aws_backup_restore_testing_selection" "catalog" {
  name                      = "catalog_database"
  restore_testing_plan_name = aws_backup_restore_testing_plan.platform.name
  protected_resource_type   = "RDS"
  iam_role_arn              = aws_iam_role.backup.arn
  protected_resource_arns   = [local.catalog_database_arn]
  # In the subnet group it lives in (the platform's).
  restore_metadata_overrides = {
    dbInstanceClass     = local.catalog_database.instance_class
    dbSubnetGroupName   = aws_db_subnet_group.platform.name
    vpcSecurityGroupIds = jsonencode([aws_security_group.restore_drill.id])
  }
  validation_window_hours = local.backup.restore_test.validation_window_hours
}

# A backup or restore job that ends badly tells the alarm topic, as a Chatbot custom notification published with
# the role that publishes the alarms' OK (alarm-channel.tf alarm_ok: sns:Publish on the topic only). A restore job's event
# names its state status, not state (AWS Backup developer guide, "Restore testing validation"), so its rule is its own.
resource "aws_cloudwatch_event_rule" "backup_failed" {
  for_each    = { backup = "state", restore = "status" }
  name        = each.key == "backup" ? "${local.project}-backup-failed" : "${local.project}-restore-failed"
  description = "An AWS Backup ${each.key} job of the platform that failed (contract backup.failed_states)."
  event_pattern = jsonencode({
    source        = ["aws.backup"]
    "detail-type" = each.key == "backup" ? ["Backup Job State Change"] : ["Restore Job State Change"]
    detail        = { (each.value) = local.backup.failed_states }
  })
}

resource "aws_cloudwatch_event_target" "backup_failed" {
  for_each = aws_cloudwatch_event_rule.backup_failed
  rule     = each.value.name
  arn      = aws_sns_topic.alarms.arn
  role_arn = aws_iam_role.alarm_ok.arn
  input_transformer {
    input_paths = { kind = "$.detail-type", state = "$.detail.${each.key == "backup" ? "state" : "status"}", resource = "$.detail.resourceArn", time = "$.time" }
    # A literal template, as the alarms' OK: jsonencode would escape a placeholder's angle brackets.
    input_template = <<-EOT
      {"version": "1.0", "source": "custom", "content": {"textType": "client-markdown", "title": "Backup failed: <kind>", "description": "<kind>: <state> for <resource> at <time>. AWS Backup console, Jobs."}}
    EOT
  }
}

# No copy finished in the vault for a day (contract backup.daily.late_reason).
module "backup_late" {
  source = "../alarm"
  name   = "${local.project}-backup-late"
  broken = "${local.backup.daily.late_after_hours}시간째 끝난 백업이 없음: 지금 DB 를 잃으면 하루보다 많이 잃음"
  look   = "AWS Backup 의 Jobs. 금고는 ${aws_backup_vault.platform.name}"
  act    = "백업을 손으로 한 번 돌리고, 안 돈 까닭을 고침"
  told   = "slack"
  watch = {
    of = {
      namespace  = "AWS/Backup", metric = "NumberOfBackupJobsCompleted"
      dimensions = { BackupVaultName = aws_backup_vault.platform.name }, statistic = "Sum", period = 3600
    }
    under   = 1
    periods = local.backup.daily.late_after_hours
    missing = "breaching"
  }
}

# Taken as they are, not made anew: one deploy later these go.
moved {
  from = aws_cloudwatch_metric_alarm.backup_late
  to   = module.backup_late.aws_cloudwatch_metric_alarm.this
}
