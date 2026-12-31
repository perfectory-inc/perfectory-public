# What a run may do with the tables at AWS Glue's catalog (infra/aws-ci-root/tables.tf), which knows it by its task's role
# alone: the grants are the declaration's (config/lakekeeper-declaration.v1.json), as they are at the Lakekeeper catalog,
# which lends each run what its client is granted. A lane reads what it selects, and the tables whose release mark says
# where to (their grant is `mark`), and moves what it writes; no lane makes, drops or deletes one.

locals {
  warehouse    = jsondecode(file("${path.module}/../../config/lakekeeper-prod.contract.json")).warehouse
  tables_home  = "arn:aws:s3:::${local.warehouse.bucket}"
  tables_files = "${local.tables_home}/${local.warehouse.key_prefix}"
  glue_arn     = "arn:aws:glue:${local.contract.region}:${local.contract.account.id}"
  # Glue asks a right to a table of the catalog and of the table's database too.
  glue_over_tables = concat(["${local.glue_arn}:catalog"], [for space in local.warehouse.namespaces : "${local.glue_arn}:database/${space}"])
  glue_tables      = [for space in local.warehouse.namespaces : "${local.glue_arn}:table/${space}/*"]
}

# Of each lane whose tables are there (contract lakehouse.glue_lanes): its run's role takes it, and the role of the task
# its command runs in, where it has one (collect.tf, task-lanes.tf).
data "aws_iam_policy_document" "lane_tables" {
  for_each = { for id in local.contract.lakehouse.glue_lanes : id => {
    reads  = setsubtract(flatten([for right in ["select", "mark"] : try(local.lakekeeper_lanes[id][right], [])]), try(local.lakekeeper_lanes[id].write, []))
    writes = try(local.lakekeeper_lanes[id].write, [])
  } }
  statement {
    sid       = "ReadWhatItSelects"
    actions   = ["glue:GetCatalog", "glue:GetDatabase", "glue:GetTable"]
    resources = concat(local.glue_over_tables, [for table in each.value.reads : "${local.glue_arn}:table/${replace(table, ".", "/")}"])
  }
  statement {
    sid       = "MoveWhatItWrites"
    actions   = ["glue:GetTable", "glue:UpdateTable"]
    resources = concat(local.glue_over_tables, [for table in each.value.writes : "${local.glue_arn}:table/${replace(table, ".", "/")}"])
  }
  # Which file a table is made of is what its metadata says, and a role's policy has no room to name every folder: a lane
  # reads any table's file, and adds files to its own tables alone, whose folders begin with their names.
  statement {
    sid       = "ReadTheTablesFiles"
    actions   = ["s3:GetObject"]
    resources = ["${local.tables_files}/*"]
  }
  statement {
    sid       = "AddFilesToItsOwn"
    actions   = ["s3:AbortMultipartUpload", "s3:PutObject"]
    resources = distinct([for table in each.value.writes : "${local.tables_files}/${replace(trimsuffix(table, "__current"), ".", "/")}*"])
  }
}
