# What a task may do with the tables at AWS Glue's catalog (infra/aws-ci-root/tables.tf), which knows it by its role alone,
# and the task that brings the tables there to their contracts. Every role has its rights wherever the tables are now:
# the contract's lakehouse.catalog says only what a task is told (glue_catalog here, collect_lane.py catalog_client for a
# lane's run) and which of the two reconciles a deployment runs (the other: infra/aws-lakekeeper reconciler.tf).

locals {
  lakekeeper   = jsondecode(file("${path.module}/../../config/lakekeeper-prod.contract.json"))
  declared     = jsondecode(file("${path.module}/../../config/lakekeeper-declaration.v1.json")).tables
  warehouse    = local.lakekeeper.warehouse
  tables_home  = "arn:aws:s3:::${local.warehouse.bucket}"
  tables_files = "${local.tables_home}/${local.warehouse.key_prefix}"
  glue_arn     = "arn:aws:glue:${local.contract.region}:${local.contract.account.id}"
  # Glue asks a right to a table of the catalog and of the table's database too.
  glue_over_tables = concat(["${local.glue_arn}:catalog"], [for space in local.warehouse.namespaces : "${local.glue_arn}:database/${space}"])
  glue_tables      = [for space in local.warehouse.namespaces : "${local.glue_arn}:table/${space}/*"]
  at_glue          = local.contract.lakehouse.catalog == "glue"
  glue_catalog = {
    FOUNDATION_PLATFORM_LAKEHOUSE_CATALOG_PROVIDER = "aws_glue"
    FOUNDATION_PLATFORM_LAKEHOUSE_CATALOG_URI      = "https://glue.${local.contract.region}.amazonaws.com/iceberg"
    FOUNDATION_PLATFORM_LAKEHOUSE_WAREHOUSE        = local.contract.account.id
  }
  # What each lane changes: the tables it writes, and those it only keeps a tag on, which is a commit too.
  lane_changes = { for id, lane in local.lakekeeper_lanes : id => distinct(concat(try(lane.write, []), try(lane.pin, []))) }
  # The same as a policy names them. It has no room for every name: a table and its current table are one where no other
  # declared table's name begins as theirs.
  lane_changes_named = { for id, tables in local.lane_changes : id => flatten([
    for base in distinct([for table in tables : trimsuffix(table, "__current")]) :
    alltrue([for table in local.declared : contains(tables, table) if startswith(table, base)]) ? ["${base}*"] :
    [for table in tables : table if trimsuffix(table, "__current") == base]
  ]) }
  # The folder each table's own begins with, which keeps the name the table was made by (contract lakehouse.folders), and
  # what a lane adds files to, named the same way: `<name>-<uuid>/`, or `<name>/` of the ones made before 2026-12-04.
  table_folders = { for table in local.declared : table =>
    replace(table, trimsuffix(table, "__current"), lookup(local.contract.lakehouse.folders, trimsuffix(table, "__current"), trimsuffix(table, "__current")))
  }
  lane_folders = { for id, tables in local.lane_changes : id => flatten([
    for base in distinct([for table in tables : trimsuffix(local.table_folders[table], "__current")]) :
    alltrue([for table, folder in local.table_folders : contains(tables, table) if startswith(folder, base)]) ? ["${base}*"] :
    flatten([for table in tables : ["${local.table_folders[table]}-*", "${local.table_folders[table]}/*"] if trimsuffix(local.table_folders[table], "__current") == base])
  ]) }
  # What each lane's policies let it read, fifty tables in one: one has no room for the names of more.
  lane_reads = merge([for id, lane in local.lakekeeper_lanes : {
    for part, tables in coalescelist(chunklist(tolist(setsubtract(concat(try(lane.select, []), try(lane.mark, [])), local.lane_changes[id])), 50), [[]]) :
    part == 0 ? id : "${id}-${part + 1}" => { lane = id, tables = tables, suffix = part == 0 ? "" : "-${part + 1}", changes = part == 0 ? local.lane_changes_named[id] : [] }
  }]...)
}

# Of each lane the declaration grants a table (config/lakekeeper-declaration.v1.json). It reads what it selects, and the
# tables whose release mark says where to (their grant is `mark`), and moves what it writes; no lane makes, drops or
# deletes one.
data "aws_iam_policy_document" "lane_tables" {
  for_each = local.lane_reads
  statement {
    sid     = "ReadWhatItSelects"
    actions = ["glue:GetCatalog", "glue:GetDatabase", "glue:GetTable"]
    resources = concat(local.glue_over_tables, [
      for table in each.value.tables : "${local.glue_arn}:table/${replace(table, ".", "/")}"
    ])
  }
  # Which file a table is made of is what its metadata says, and a policy has no room to name every folder: a lane reads
  # any table's file.
  statement {
    sid       = "ReadTheTablesFiles"
    actions   = ["s3:GetObject"]
    resources = ["${local.tables_files}/*"]
  }
  dynamic "statement" {
    for_each = length(each.value.changes) > 0 ? [each.value.changes] : []
    content {
      sid       = "MoveWhatItWrites"
      actions   = ["glue:GetTable", "glue:UpdateTable"]
      resources = concat(local.glue_over_tables, [for table in statement.value : "${local.glue_arn}:table/${replace(table, ".", "/")}"])
    }
  }
}

# Policies of its own, for a role's own policies have no room for them beside the rest (contract ci.size_limits). Both roles
# a lane has take them: its run's, and its task's where its command runs in one (task-lanes.tf).
resource "aws_iam_policy" "lane_tables" {
  for_each = data.aws_iam_policy_document.lane_tables
  name     = "${local.project}-${local.lane_role_suffix[local.lane_reads[each.key].lane]}-tables${local.lane_reads[each.key].suffix}"
  policy   = each.value.json
}

resource "aws_iam_role_policy_attachment" "lane_tables" {
  for_each   = aws_iam_policy.lane_tables
  role       = aws_iam_role.lane[local.lane_reads[each.key].lane].name
  policy_arn = each.value.arn
}

resource "aws_iam_role_policy_attachment" "task_lane_tables" {
  for_each   = { for id, part in local.lane_reads : id => part.lane if contains(keys(aws_iam_role.task_lane), part.lane) }
  role       = aws_iam_role.task_lane[each.value].name
  policy_arn = aws_iam_policy.lane_tables[each.key].arn
}

# The files it adds to the tables it moves, in the same two roles' own policies (collect.tf, task-lanes.tf).
data "aws_iam_policy_document" "lane_files" {
  for_each = { for id, folders in local.lane_folders : id => folders if length(folders) > 0 }
  statement {
    sid       = "AddFilesToItsOwn"
    actions   = ["s3:AbortMultipartUpload", "s3:PutObject"]
    resources = [for folder in each.value : "${local.tables_files}/${replace(folder, ".", "/")}"]
  }
}

# What reads every table: the checks of production (check.tf), a contract's judge (contract-check.tf) and the training's
# export (matching.tf).
data "aws_iam_policy_document" "read_tables" {
  statement {
    sid       = "ReadEveryTable"
    actions   = ["glue:GetCatalog", "glue:GetDatabase", "glue:GetTable"]
    resources = concat(local.glue_over_tables, local.glue_tables)
  }
  statement {
    sid       = "ReadEveryTablesFiles"
    actions   = ["s3:GetObject"]
    resources = ["${local.tables_files}/*"]
  }
}

# What makes the tables and brings them to their contracts: the reconcile below, and until the lanes are switched the
# tables' move, which tries it (table-move.tf).
data "aws_iam_policy_document" "make_tables" {
  statement {
    sid       = "MakeAndMoveTheTables"
    actions   = ["glue:CreateTable", "glue:GetCatalog", "glue:GetDatabase", "glue:GetTable", "glue:GetTables", "glue:UpdateTable"]
    resources = concat(local.glue_over_tables, local.glue_tables)
  }
  statement {
    sid       = "AddTheTablesFiles"
    actions   = ["s3:AbortMultipartUpload", "s3:GetObject", "s3:PutObject"]
    resources = ["${local.tables_files}/*"]
  }
}

# The reconcile (the publisher's reconcile-lakehouse-tables): every declared table there and at its contract, and nothing
# else, before a run of the release starts. It alone drops a table, one the contract retires, and leaves its files. It
# is told no secret, so the role it works as also starts it.
resource "aws_iam_role" "lakehouse_tables" {
  name                 = "${local.project}-lakehouse-tables"
  assume_role_policy   = data.aws_iam_policy_document.ecs_tasks_assume.json
  permissions_boundary = local.workload_boundary
}

data "aws_iam_policy_document" "lakehouse_tables" {
  source_policy_documents = [data.aws_iam_policy_document.make_tables.json]
  statement {
    sid       = "WriteItsLogs"
    actions   = ["logs:CreateLogStream", "logs:PutLogEvents"]
    resources = ["${aws_cloudwatch_log_group.dagster.arn}:log-stream:lakehouse-tables/*"]
  }
  statement {
    sid       = "DropWhatIsRetired"
    actions   = ["glue:DeleteTable"]
    resources = concat(local.glue_over_tables, local.glue_tables)
  }
}

resource "aws_iam_role_policy" "lakehouse_tables" {
  name   = "lakehouse-tables"
  role   = aws_iam_role.lakehouse_tables.id
  policy = data.aws_iam_policy_document.lakehouse_tables.json
}

resource "aws_ecs_task_definition" "lakehouse_tables" {
  family                   = "${local.project}-lakehouse-tables"
  requires_compatibilities = ["FARGATE"]
  network_mode             = "awsvpc"
  cpu                      = local.contract.ecs.one_off_task_size.cpu
  memory                   = local.contract.ecs.one_off_task_size.memory
  task_role_arn            = aws_iam_role.lakehouse_tables.arn
  execution_role_arn       = aws_iam_role.lakehouse_tables.arn
  runtime_platform {
    cpu_architecture        = "ARM64"
    operating_system_family = "LINUX"
  }
  container_definitions = jsonencode([{
    name       = "lakehouse-tables"
    image      = var.dagster_image
    essential  = true
    entryPoint = ["/opt/foundation-platform/release/foundation-outbox-publisher"]
    command    = ["reconcile-lakehouse-tables"]
    environment = [for name, value in merge(local.glue_catalog, {
      # Gzipped, as the other catalog's: ECS takes a definition of 64 KiB.
      LAKEHOUSE_RECONCILE_DECLARATION = base64gzip(jsonencode(merge(local.lakekeeper.reconciler, {
        warehouse = local.warehouse
        tables    = local.declared
        # A lane's rights there are its role's (lane_tables above).
        lanes    = {}
        operator = ""
      })))
    }) : { name = name, value = value }]
    readonlyRootFilesystem = false
    logConfiguration = merge(local.one_off_logs, {
      options = merge(local.one_off_logs.options, { awslogs-stream-prefix = "lakehouse-tables" })
    })
  }])
  depends_on = [aws_iam_role_policy.lakehouse_tables, aws_iam_role_policy_attachment.image_pull]
  lifecycle {
    enabled = local.at_glue
  }
}

# Once a release, whose image is a new definition; a failed run fails the apply before the code servers move, and stays
# tainted, so the next apply runs it again.
resource "terraform_data" "lakehouse_tables" {
  triggers_replace = {
    definition = aws_ecs_task_definition.lakehouse_tables.revision
  }
  provisioner "local-exec" {
    interpreter = ["bash"]
    command     = "${path.module}/../aws-base/pre-deploy.sh"
    environment = merge(local.one_off_run_environment, {
      TASK_DEFINITION = "${aws_ecs_task_definition.lakehouse_tables.family}:${aws_ecs_task_definition.lakehouse_tables.revision}"
    })
  }
  lifecycle {
    enabled = local.at_glue
  }
}
