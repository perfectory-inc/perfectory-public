# The audit chain's move to AWS (W130 P3 with W136, root ADR-0584; config/ledger-dumps.contract.json `audit-ledger`).
#
# In the P3 window the host's audit writers stopped, a last digest was made and witnessed, and the host job
# bronze_ledger_export dumped the chain once (2026-12-11; the job retired with the host, W136): a data-only pg_dump of audit.event,
# digest, digest_witness and import_cursor, with their counts and the events' rows_sha256. This one-off restores the
# export `audit_ledger_export` names into the AWS foundation database, after the migrations (the tables and W136's
# audit.record_move are there):
#
# 1. `fetch` (the code location's image; the task's role invokes only the ledger import's alias of the credential vendor,
#    read-only on the exports) copies the export into the task's volume (orchestration/foundation_dagster/ledger_dump.py);
# 2. `restore` (Postgres's image, as the migrator, which owns the tables) restores it in one transaction into an empty
#    chain, with the tables' own triggers off while the host's rows go in (their snapshots are the host cluster's), then
#    records the move (audit.record_move: the epoch's last digest and seq, refused unless every row is digested and
#    witnessed and verify_all is clean) and compares every count and the events' rows_sha256 with the export's
#    (audit-ledger-restore.sql). Run again over its own move it passes; over anything else it fails and rolls back.
#
# The dump's sha256 is pinned beside its name, read from the export and reviewed in the window's change, as for the
# identity ledger (identity-ledger.tf): the restore runs the dump as the tables' owner and other host jobs hold the key
# that writes the exports' prefix. It runs when the name or digest changes; until the window both are null.
locals {
  # The host export to restore, `<date>-audit-ledger`, and its dump's sha256, pinned in the P3 window (2026-12-11,
  # W130c): the host's audit_import off (#2284), its last audit_digest (260) covering all 2,874 events and witnessed,
  # audit_digest off (#2317), then bronze_ledger_export wrote this export at 06:53Z; the sha256 is the dump's, read back
  # from the bucket. W136's migration (audit.chain_move, audit.record_move) is on this database (#2196).
  audit_ledger_export = "2026-12-11-audit-ledger"
  audit_ledger_sha256 = "59fd8b02ce9d5437bbd704c6b186f447569b2792353048cad510b96282775ce6"
  audit_ledger_volume = "move"
  audit_ledger_logs = merge(local.one_off_logs, {
    options = merge(local.one_off_logs.options, { awslogs-stream-prefix = "database-audit_ledger" })
  })
  ledger_exports = jsondecode(file("${path.module}/../../config/ledger-dumps.contract.json")).prefix
}

resource "aws_iam_role" "audit_ledger" {
  name                 = "${local.project}-audit-ledger"
  assume_role_policy   = data.aws_iam_policy_document.ecs_tasks_assume.json
  permissions_boundary = local.workload_boundary
}

resource "aws_iam_role_policy" "audit_ledger" {
  name   = "audit-ledger"
  role   = aws_iam_role.audit_ledger.id
  policy = data.aws_iam_policy_document.ledger_dump_fetch.json
}

resource "aws_ecs_task_definition" "audit_ledger" {
  family                   = "${local.project}-audit-ledger"
  requires_compatibilities = ["FARGATE"]
  network_mode             = "awsvpc"
  cpu                      = local.contract.ecs.ledger_task_size.cpu
  memory                   = local.contract.ecs.ledger_task_size.memory
  task_role_arn            = aws_iam_role.audit_ledger.arn
  execution_role_arn       = aws_iam_role.one_off_execution["audit_ledger"].arn
  runtime_platform {
    cpu_architecture        = "ARM64"
    operating_system_family = "LINUX"
  }
  volume {
    name = local.audit_ledger_volume
  }
  container_definitions = jsonencode([
    {
      name      = "fetch"
      image     = var.dagster_image
      essential = false
      # The task's volume belongs to root.
      user             = "0"
      command          = ["python", "orchestration/foundation_dagster/ledger_dump.py", "fetch", "audit-ledger", coalesce(local.audit_ledger_export, "unset"), coalesce(local.audit_ledger_sha256, "unset"), "/move"]
      environment      = [{ name = "AWS_REGION", value = local.contract.region }]
      mountPoints      = [{ sourceVolume = local.audit_ledger_volume, containerPath = "/move" }]
      logConfiguration = local.audit_ledger_logs
    },
    {
      name       = "restore"
      image      = local.postgres_image
      essential  = true
      dependsOn  = [{ containerName = "fetch", condition = "SUCCESS" }]
      entryPoint = ["/bin/sh", "-c"]
      command = [join(" && ", [
        "pg_restore --data-only --file=/move/restore.sql /move/audit-ledger.dump",
        "printf '%s' \"$RESTORE_SQL\" > /move/restore-ledger.sql",
        "exec psql --no-psqlrc --single-transaction --set ON_ERROR_STOP=1 --set counts=\"$(cat /move/counts.json)\" --set facts=\"$(cat /move/facts.json)\" --set dump_key=\"$DUMP_KEY\" --set dump_sha256=\"$DUMP_SHA256\" --file /move/restore-ledger.sql",
      ])]
      environment = concat(local.database_address, [
        { name = "PGUSER", value = local.foundation.migrator_username },
        { name = "PGDATABASE", value = local.foundation.name },
        { name = "RESTORE_SQL", value = file("${path.module}/audit-ledger-restore.sql") },
        { name = "DUMP_KEY", value = "${local.ledger_exports}${coalesce(local.audit_ledger_export, "unset")}.dump" },
        { name = "DUMP_SHA256", value = coalesce(local.audit_ledger_sha256, "unset") },
      ])
      secrets          = [{ name = "PGPASSWORD", valueFrom = local.migrator_password }]
      mountPoints      = [{ sourceVolume = local.audit_ledger_volume, containerPath = "/move" }]
      logConfiguration = local.audit_ledger_logs
    },
  ])
}

resource "terraform_data" "audit_ledger" {
  triggers_replace = {
    export = local.audit_ledger_export
    sha256 = local.audit_ledger_sha256
  }
  provisioner "local-exec" {
    interpreter = ["bash"]
    command     = "${path.module}/pre-deploy.sh"
    environment = local.one_off_run_environment.audit_ledger
  }
  depends_on = [terraform_data.database_migrate, aws_iam_role_policy.audit_ledger, aws_iam_role_policy.one_off_execution]

  lifecycle {
    enabled = local.audit_ledger_export != null && local.audit_ledger_sha256 != null
  }
}
