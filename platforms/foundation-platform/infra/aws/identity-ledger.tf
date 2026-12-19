# The identity ledger's move to AWS (owner D2 2026-12-08: a fresh Zitadel v4, the owner re-enrols, the identity ledger
# moves by dump and restore with its rows counted before and after, and the one staff member is re-linked to the new
# Zitadel; root ADR-0644 2026-12-09 addendum, W130).
#
# The host job bronze_ledger_export wrote the identity database's ledger once (2026-12-09; the job retired with the
# host, W136; config/ledger-dumps.contract.json `identity-ledger`):
# a data-only pg_dump and its counts under control/evidence/ledger_move/. This one-off restores the export
# `identity_ledger_export` names into the AWS identity database, after the migrations (the tables are there) and the
# identity configuration (its results hold the owner's new subject):
#
# 1. `fetch` (the code location's image; the task's role invokes only the ledger import's alias of the credential
#    vendor, read-only on the exports) copies the export into the task's volume (orchestration/foundation_dagster/ledger_dump.py);
# 2. `restore` (Postgres's image, as the identity migrator, which owns the tables) restores it in one transaction,
#    re-links the staff member to the owner's subject and compares every table's rows with the export's counts
#    (identity-ledger-restore.sql). Run again over its own restore it passes; over anything else it fails and rolls back.
#
# The restore runs what the dump holds as the tables' owner, and the exports' prefix is written with the host's lakehouse
# writer key, which other host jobs hold too. So the window's change pins the dump's sha256 beside its name, read from
# the export and reviewed there, and `fetch` passes no other bytes.
#
# It runs when the name or digest changes, not on a new image or definition: after the restore identity-api writes the
# ledger, so a later run would find more rows than the export. Until the staff console's window (the staff plane's move)
# both were null and nothing ran; the task's definition was there from the start, so the window's apply only runs it.
locals {
  # The host export to restore, `<date>-identity-ledger`, and its dump's sha256; set in the staff console's window.
  # 2026-12-10 (W130c): the host's export of 2026-12-09 09:44Z (staff 1, staff_role 1, service_principal 4,
  # service_capability_grant_record 4, outbox_event 1; the host's ledger counted the same on 2026-12-10 00:21Z), its
  # dump's sha256 read from the export with the laptop's lakehouse reader key.
  identity_ledger_export = "2026-12-09-identity-ledger"
  identity_ledger_sha256 = "495f2d58fa8705b2a0e1d2059ebc91efd329b923e9658c0ded9b438b9d5233c5"
  # 2026-12-10: the 01:05Z restore linked the staff member to `<nil>` (the owner's id was absent; W130c).
  identity_ledger_correction = "2026-12-10-owner-subject"
  identity_ledger_volume     = "move"
}

resource "aws_iam_role" "identity_ledger" {
  name                 = "${local.project}-identity-ledger"
  assume_role_policy   = data.aws_iam_policy_document.ecs_tasks_assume.json
  permissions_boundary = local.workload_boundary

  lifecycle {
    enabled = local.identity_runs
  }
}

# The fetch of every ledger's export (ledger_dump.py): the ledger import's alias of the credential vendor, read-only on
# the exports. The audit ledger's restore uses it too (audit-ledger.tf).
data "aws_iam_policy_document" "ledger_dump_fetch" {
  statement {
    sid       = "AskTheVendorForTheExports"
    actions   = ["lambda:InvokeFunction"]
    resources = [aws_lambda_alias.ledger_import.arn]
  }
}

resource "aws_iam_role_policy" "identity_ledger" {
  name   = "identity-ledger"
  role   = aws_iam_role.identity_ledger.id
  policy = data.aws_iam_policy_document.ledger_dump_fetch.json

  lifecycle {
    enabled = local.identity_runs
  }
}

resource "aws_ecs_task_definition" "identity_ledger" {
  family                   = "${local.project}-identity-ledger"
  requires_compatibilities = ["FARGATE"]
  network_mode             = "awsvpc"
  cpu                      = local.contract.ecs.ledger_task_size.cpu
  memory                   = local.contract.ecs.ledger_task_size.memory
  task_role_arn            = aws_iam_role.identity_ledger.arn
  execution_role_arn       = aws_iam_role.identity_execution["ledger"].arn
  runtime_platform {
    cpu_architecture        = "ARM64"
    operating_system_family = "LINUX"
  }
  volume {
    name = local.identity_ledger_volume
  }
  container_definitions = jsonencode([
    {
      name      = "fetch"
      image     = var.dagster_image
      essential = false
      # The task's volume belongs to root.
      user             = "0"
      command          = ["python", "orchestration/foundation_dagster/ledger_dump.py", "fetch", "identity-ledger", coalesce(local.identity_ledger_export, "unset"), coalesce(local.identity_ledger_sha256, "unset"), "/move"]
      environment      = [{ name = "AWS_REGION", value = local.contract.region }]
      mountPoints      = [{ sourceVolume = local.identity_ledger_volume, containerPath = "/move" }]
      logConfiguration = local.identity_logs
    },
    {
      name       = "restore"
      image      = local.postgres_image
      essential  = true
      dependsOn  = [{ containerName = "fetch", condition = "SUCCESS" }]
      entryPoint = ["/bin/sh", "-c"]
      command = [join(" && ", [
        "pg_restore --data-only --file=/move/restore.sql /move/identity-ledger.dump",
        "printf '%s' \"$RESTORE_SQL\" > /move/restore-ledger.sql",
        "exec psql --no-psqlrc --single-transaction --set ON_ERROR_STOP=1 --set counts=\"$(cat /move/counts.json)\" --set owner_subject=\"$OWNER_SUBJECT\" --file /move/restore-ledger.sql",
      ])]
      environment = concat(local.database_address, [
        { name = "PGUSER", value = local.identity.database.migrator },
        { name = "PGDATABASE", value = local.identity.database.name },
        { name = "RESTORE_SQL", value = file("${path.module}/identity-ledger-restore.sql") },
      ])
      secrets = [
        { name = "PGPASSWORD", valueFrom = "${aws_secretsmanager_secret.identity_database.arn}:migrator::" },
        { name = "OWNER_SUBJECT", valueFrom = "${aws_secretsmanager_secret.identity_results.arn}:owner_subject::" },
      ]
      mountPoints      = [{ sourceVolume = local.identity_ledger_volume, containerPath = "/move" }]
      logConfiguration = local.identity_logs
    },
  ])

  lifecycle {
    enabled = local.identity_runs
  }
}

resource "terraform_data" "identity_ledger" {
  # And once more for a pinned correction: a ledger already restored takes the restore's check branch, which re-links
  # only a staff member linked to no user and appends that change to the outbox. Not every configuration run: the
  # service's own rows grow after the move, and the check counts the export's.
  triggers_replace = {
    export     = local.identity_ledger_export
    sha256     = local.identity_ledger_sha256
    correction = local.identity_ledger_correction
  }
  provisioner "local-exec" {
    interpreter = ["bash"]
    command     = "${path.module}/pre-deploy.sh"
    environment = merge(local.identity_run_environment, { TASK_DEFINITION = "${aws_ecs_task_definition.identity_ledger.family}:${aws_ecs_task_definition.identity_ledger.revision}" })
  }
  depends_on = [terraform_data.identity_migrate, terraform_data.identity_config, aws_iam_role_policy.identity_ledger, aws_iam_role_policy.identity_execution]

  lifecycle {
    enabled = local.identity_runs && local.identity_ledger_export != null && local.identity_ledger_sha256 != null
  }
}
