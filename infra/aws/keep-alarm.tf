# Tells the alarm topic what cannot be taken back, tried or done, by whoever does it: the root user signs in, a database
# loses its deletion protection or its automated backups or is renamed, a database, a backup, a secret or a key is
# deleted, a kept bucket's lifecycle or versioning changes. What no CI or run role may do at all is infra/aws-ci-root's
# (keep.tf); a refused try is told as well, since CloudTrail records it with its error.
#
# Left out by name: the copies a run restores and sweeps (orchestration/foundation_dagster/restored_database.py) and
# AWS Backup's restore tests, the snapshots the pipeline makes before an apply (scripts/deploy/aws-stack.py) and AWS
# Backup's, which end by their age. A rename is told, so a kept database does not leave under their names unseen.

locals {
  keep_alarm_buckets = [local.member_api.contact_keys.bucket, local.contract.customer_photos.copy_bucket]
  # Where CloudTrail records a root sign-in: one of these, never this Region (CloudTrail user guide, Console sign-in events).
  root_sign_in_regions = toset(["us-east-1", "us-east-2", "us-west-2"])
}

resource "aws_cloudwatch_event_rule" "keep" {
  name        = "${local.project}-irreversible"
  description = "The root user signed in, or something that cannot be taken back was tried (keep-alarm.tf)."
  event_pattern = jsonencode({
    source = ["aws.backup", "aws.kms", "aws.rds", "aws.s3", "aws.secretsmanager", "aws.signin"]
    detail = { "$or" = [
      { eventName = ["ConsoleLogin"], userIdentity = { type = ["Root"] } },
      {
        eventName = [
          "DeleteBackupPlan", "DeleteBackupSelection", "DeleteBackupVaultLockConfiguration", "DeleteRecoveryPoint",
          "DeleteDBInstanceAutomatedBackup", "DeleteSecret", "DisableKey", "ScheduleKeyDeletion",
        ]
      },
      {
        eventName = ["DeleteDBInstance"]
        requestParameters = { dBInstanceIdentifier = [
          { exists = false }, { "anything-but" = { wildcard = ["${local.project}-restored-*", "awsbackup-restore-test-*"] } },
        ] }
      },
      {
        eventName = ["DeleteDBSnapshot"]
        requestParameters = { dBSnapshotIdentifier = [
          { exists = false }, { "anything-but" = { wildcard = ["*-pre-apply-*", "awsbackup:*"] } },
        ] }
      },
      {
        eventName = ["ModifyDBInstance"]
        requestParameters = { "$or" = [
          { deletionProtection = [false] },
          { backupRetentionPeriod = [{ numeric = ["<", local.contract.backup.daily.retention_days] }] },
          { newDBInstanceIdentifier = [{ exists = true }] },
        ] }
      },
      {
        eventName         = ["DeleteBucketLifecycle", "PutBucketLifecycle", "PutBucketVersioning"]
        requestParameters = { bucketName = local.keep_alarm_buckets }
      },
    ] }
  })
}

resource "aws_cloudwatch_event_target" "keep" {
  rule     = aws_cloudwatch_event_rule.keep.name
  arn      = data.aws_sns_topic.alarms.arn
  role_arn = data.aws_iam_role.alarm_ok.arn
  input_transformer {
    input_paths = { event = "$.detail.eventName", who = "$.detail.userIdentity.arn", error = "$.detail.errorCode", at = "$.time" }
    # A literal template, as the alarms' OK: jsonencode would escape a placeholder's angle brackets.
    input_template = <<-EOT
      {"version": "1.0", "source": "custom", "content": {"textType": "client-markdown", "title": "URGENT: <event>", "description": "<who> called <event> at <at> (error: <error>). An empty error means it was done. If nobody planned it, stop the caller first; CloudTrail in ${local.contract.region} holds the whole request."}}
    EOT
  }
}

# To this Region's bus and so to the rule above, by the role that carries us-east-1's alarms (infra/aws-base alarm-channel.tf alarm_relay).
resource "aws_cloudwatch_event_rule" "root_sign_in" {
  for_each    = local.root_sign_in_regions
  region      = each.key
  name        = "${local.project}-root-sign-in"
  description = "The root user's console sign-in goes to the bus of ${local.contract.region}, which tells it."
  event_pattern = jsonencode({
    source = ["aws.signin"]
    detail = { eventName = ["ConsoleLogin"], userIdentity = { type = ["Root"] } }
  })
}

resource "aws_cloudwatch_event_target" "root_sign_in" {
  for_each = aws_cloudwatch_event_rule.root_sign_in
  region   = each.key
  rule     = each.value.name
  arn      = "arn:aws:events:${local.contract.region}:${local.contract.account.id}:event-bus/default"
  role_arn = data.aws_iam_role.alarm_relay.arn
}
