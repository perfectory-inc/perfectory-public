# The credential vendor and the lanes' run roles. A lane is data (config/aws-platform.contract.json,
# collect.lanes: its role's suffix and its scope); no block here names one. Only the vendor's object half is here
# (coordinator 2026-11-27): a lane reaches a table through the Lakekeeper catalog, with its own client,
# whose slot infra/aws-lakekeeper makes for each lane config/lakekeeper-declaration.v1.json grants, and which the lane's
# role alone reads.

locals {
  collect     = local.contract.collect
  project     = local.contract.tags.project
  vendor_name = "${local.project}-r2-vend"
  # A lane's run role name is the project's prefix and this: IAM caps the name at 64, so a longer one keeps its first 55
  # characters and ends in its own sha256's first 8, the CDK's unique-name rule (incident: B2 plan). Same text in
  # infra/aws-lakekeeper; collect_lane.lane_role_name.
  lane_role_suffix = { for id, lane in local.collect.lanes : id => length("${local.project}-${lane.role}") <= 64 ? lane.role : "${substr(lane.role, 0, 54 - length(local.project))}-${substr(sha256("${local.project}-${lane.role}"), 0, 8)}" }
  lakehouse_bucket = jsondecode(file("${path.module}/../../config/r2-connections.contract.json")).connections.lakehouse.expected_values.FOUNDATION_PLATFORM_R2_LAKEHOUSE_BUCKET
  tile_bucket      = jsondecode(file("${path.module}/../../config/r2-connections.contract.json")).connections.tile_derivatives.expected_values.FOUNDATION_PLATFORM_R2_TILE_DERIVATIVES_BUCKET
  # The runtime manifest the tile edge serves, its pointer and immutable copies: every tile lane's release writes it, and
  # the lane that switches the edition reads it (contract collect.serving_edition_lane), so no lane names them.
  tile_runtime_manifest = jsondecode(file("${path.module}/../../config/r2-connections.contract.json")).vector_tile_gateway.runtime_manifest
  tile_lists            = [local.tile_runtime_manifest.object_key, local.tile_runtime_manifest.copies_prefix]
  # A lane's own state prefix is generated from its id, beside the prefixes it declares (contract collect.state_reason).
  # The Worker deploys' smoke in CI is one more alias, read-only on the serving monitors' gate samples and nothing else;
  # the edge probe (edge-probe.tf) reads them through it too.
  # The production checks' r2-list is another, read-only on its areas alone (contract checks.r2_list).
  # A tile lane's tile prefixes (its unit's releases and merges, and the runtime manifest its release writes) are on
  # the tile derivatives bucket; every other lane has none.
  # A by-PNU bake lane may also be minted read-only on the one Basin table its packs still answer from, as the resolver
  # wrote it (basin_reads; infra/aws-lakekeeper/basin.tf); none once Basin is off.
  # Each lane's prefixes, a Silver refresh lane's from its source contract (generated, SSOT item 35).
  lane_prefixes = jsondecode(file("${path.module}/../../config/collect-lane-prefixes.v1.json")).lanes
  # All a lane writes: a by-PNU bake also its lane's gate sample, which the edge probe reads.
  lane_writes = { for id, lane in local.collect.lanes : id => concat(local.lane_prefixes[id].write_prefixes,
    ["${local.collect.state_prefix}${id}/"], lane.command == "run-by-pnu-bake" ? ["${local.gate_samples}${lane.environment.LANE}/"] : []) }
  # Which of them are in the work store (contract collect.work_store.prefixes), where the run's own role reaches them
  # (lane_work), and which are on R2.
  in_work_store = { for prefix in distinct(flatten([values(local.lane_writes), [for lane in values(local.lane_prefixes) : lane.read_prefixes]])) :
  prefix => anytrue([for stored in local.collect.work_store.prefixes : startswith(prefix, stored)]) }
  # shortcut: the documents' one copy from R2 to the work store (by_pnu_rollback.py COPY_SERVED), which the lane that
  # switches the edition makes of every lane's; goes with that word once the front door reads the work store.
  served_copy = { for id, lane in local.collect.lanes : id => [for prefix in local.collect.work_store.prefixes : prefix
  if id == local.collect.serving_edition_lane && endswith(prefix, "/") && prefix != local.collect.work_store.expiring_prefix] }
  vendor_lanes = merge({ for id, lane in local.collect.lanes : id => {
    write_prefixes     = [for prefix in local.lane_writes[id] : prefix if !local.in_work_store[prefix] || contains(local.collect.work_store.copied_to_r2, prefix)]
    read_prefixes      = concat([for prefix in local.lane_prefixes[id].read_prefixes : prefix if !local.in_work_store[prefix]], local.served_copy[id])
    tile_prefixes      = try(concat(lane.tiles.r2_prefixes, local.tile_lists), [])
    tile_read_prefixes = id == local.collect.serving_edition_lane ? local.tile_lists : []
    basin_reads        = local.basin_on && lane.command == "run-by-pnu-bake"
    } }, {
    (local.by_pnu_smoke) = {
      write_prefixes = []
      read_prefixes  = [local.gate_samples]
    }
    (local.check_r2_list) = {
      write_prefixes = []
      read_prefixes  = local.check_r2_list_prefixes
    }
    # The sources' delivery read (source-delivery.tf): lists Bronze against the ledger.
    (local.contract.source_delivery.vend_alias) = {
      write_prefixes = []
      read_prefixes  = [jsondecode(file("${path.module}/../../config/naming.contract.json")).areas.bronze.prefix]
    }
    # The listing API's photo upload (listing-api.tf): reads and writes the upload keys, the photo keys and their
    # markers (a shown photo's, which the parcel edge serves it by).
    (local.listing_api.photos.vend_alias) = {
      write_prefixes = local.listing_photo_prefixes
      read_prefixes  = []
    }
    # The erasure run (privacy.tf): deletes the photos of a listing past its period, on the prefix the copy lane reads,
    # and the markers of the photos no shown version names.
    (local.contract.privacy.erase.vend_alias) = {
      write_prefixes = concat(local.lane_prefixes[local.contract.customer_photos.lane].read_prefixes, [local.listing_photo_marker_prefix])
      read_prefixes  = []
    }
  })
  # A lane's prefixes in the work store's bucket (work.tf): the ones it writes, a tile lane's pieces with them, and the
  # ones it only reads.
  work_bucket = "arn:aws:s3:::${local.contract.collect.work_store.bucket}"
  lane_work = { for id, lane in local.collect.lanes : id => {
    write = concat([for prefix in local.lane_writes[id] : prefix if local.in_work_store[prefix]], try([lane.tiles.work_prefix], []), local.served_copy[id])
    read  = [for prefix in local.lane_prefixes[id].read_prefixes : prefix if local.in_work_store[prefix] && !contains(local.lane_writes[id], prefix)]
  } }
  # Its callers are infra/aws-ci's role perfectory-ci-cloudflare (the Worker deploy's smoke) and the edge probe's Lambda
  # (edge-probe.tf), each of which may invoke this alias alone.
  # The key's root is the publisher's (foundation-publisher-core r2_layout/by_pnu.rs gate_sample_key).
  gate_samples = "control/by-pnu-gate-sample/"
  by_pnu_smoke = local.contract.ci.cloudflare.vend_alias
  # The production checks' r2-list (contract checks.r2_list, W134d): read-only on its areas' prefixes; its caller is the
  # check task's role alone (check.tf).
  check_r2_list          = local.contract.checks.r2_list.vend_alias
  check_r2_list_prefixes = [for area in local.contract.checks.r2_list.areas : jsondecode(file("${path.module}/../../config/naming.contract.json")).areas[area].prefix]
  # The lanes the Lakekeeper catalog grants a table (generated from the pipeline graph), and the catalog's name,
  # which names each one's client parameters (/<name>/principal/<lane>/..., /<name>/catalog/...,
  # infra/aws-lakekeeper/parameters.tf).
  lakekeeper_lanes      = jsondecode(file("${path.module}/../../config/lakekeeper-declaration.v1.json")).lanes
  lakekeeper_name       = jsondecode(file("${path.module}/../../config/lakekeeper-prod.contract.json")).name
  lakekeeper_parameters = "arn:aws:ssm:${local.contract.region}:${local.contract.account.id}:parameter/${local.lakekeeper_name}"
  lakekeeper_catalog    = [for field in ["token_uri", "scope", "catalog_uri", "warehouse"] : "${local.lakekeeper_parameters}/catalog/${field}"]
  # Basin, until A9: the served tables the Lakekeeper stack's resolver writes (infra/aws-lakekeeper/basin.tf).
  basin_on        = contains(["live", "retiring"], try(jsondecode(file("${path.module}/../../config/naming.contract.json")).areas.r2_data_catalog.status, "retired"))
  basin_parameter = "/${local.lakekeeper_name}/basin/served_tables"
  # The database role each lane's runs connect as (the contract's lane `database`, collect_lane.database_url); a lane that
  # names none opens no database, and its role may read no database secret.
  lane_database_secrets = {
    runtime        = data.aws_secretsmanager_secret.foundation_runtime.arn
    reader         = data.aws_secretsmanager_secret.foundation_reader.arn
    publisher      = data.aws_secretsmanager_secret.foundation_publisher.arn
    listing_import = data.aws_secretsmanager_secret.foundation_listing_import.arn
    broker_roster  = data.aws_secretsmanager_secret.foundation_broker_roster.arn
  }
  lane_database_secret = { for id, lane in local.collect.lanes : id => local.lane_database_secrets[lane.database] if can(lane.database) }
  # Source key slots, each with the lanes whose commands read it (contract collect.source_secrets).
  source_secrets = { for name, slot in local.collect.source_secrets : name => {
    slot  = slot
    lanes = [for id, lane in local.collect.lanes : id if contains(lane.secrets, name)]
    # A slot the Workers deploy mints (contract collect.minted_source_secrets): nobody places it.
    minted = contains(keys(try(local.collect.minted_source_secrets, {})), name)
    # An observed source's token (contract collect.observed_sources, W135): the code server's sensor reads it. A source
    # read from the database (database_head) has none.
    code_server = contains([for entry in values(try(local.collect.observed_sources, {})) : try(entry.token_secret, null)], name)
    # A Worker's load-test token (contract checks.load.load_tokens, W139b): the load task reads it.
    load = contains(values(try(local.contract.checks.load.load_tokens, {})), name)
    # The data API's engine key (contract data_api.engine_key_source): data-api.tf makes its value, its execution role
    # injects it.
    data_api = name == local.contract.data_api.engine_key_source
    # The tax office's key (contract member_api.business_registry_key): the member API's execution role injects it.
    member_api = name == local.contract.member_api.business_registry_key
    # Gongzzang's load token (contract gongzzang_app.load_token_source): gongzzang.tf makes its value, its execution role
    # injects it.
    gongzzang = name == local.contract.gongzzang_app.load_token_source
  } }
}

# The parent of every credential the vendor signs: perfectory-r2-vend-prod, a Cloudflare account API token of its own
# (infra/cloudflare-tokens), never CLOUDFLARE_API_TOKEN and never the Lakekeeper canary's token. The vendor signs with it
# (r2-vend/r2_credentials.py), so it needs object read and write on the buckets the vendor serves and nothing else. The
# owner puts its value once; OpenTofu makes the slot only and never holds a value. The slot's own policy refuses every
# reader but the vendor, the applier included.
resource "aws_secretsmanager_secret" "r2_mint_token" {
  name        = "${local.project}/r2-mint-token"
  description = "<account id>:<token> of the Cloudflare account API token perfectory-r2-vend-prod the vendor signs R2 temporary credentials with. Put by the owner; read only by the vendor."
}

data "aws_iam_policy_document" "r2_mint_token" {
  statement {
    sid       = "OnlyTheVendorReads"
    effect    = "Deny"
    actions   = ["secretsmanager:GetSecretValue"]
    resources = ["*"]
    principals {
      type        = "*"
      identifiers = ["*"]
    }
    condition {
      test     = "ArnNotEquals"
      variable = "aws:PrincipalArn"
      values   = [aws_iam_role.r2_vend.arn]
    }
  }
}

resource "aws_secretsmanager_secret_policy" "r2_mint_token" {
  secret_arn          = aws_secretsmanager_secret.r2_mint_token.arn
  policy              = data.aws_iam_policy_document.r2_mint_token.json
  block_public_policy = true
}

# A source's key (contract collect.source_secrets): put once by the owner, or minted by
# the Workers deploy (collect.minted_source_secrets), read only by the roles of the lanes whose commands read it (and of
# their files' tasks, task-lanes.tf); the slot's own policy refuses every other reader, the applier and the minter
# included. Until it holds a value those lanes ask their source nothing.
resource "aws_secretsmanager_secret" "source" {
  for_each    = local.source_secrets
  name        = "${local.project}/source/${each.value.slot}"
  description = "${each.key} of ${join(", ", concat([for id in each.value.lanes : "lane ${id}"], each.value.code_server ? ["the Dagster code server's observer"] : [], each.value.load ? ["the load test's task"] : []))}. ${each.value.data_api ? "the data API task. Made by infra/aws data-api.tf" : each.value.gongzzang ? "the Gongzzang task. Made by infra/aws gongzzang.tf" : each.value.minted ? "Minted by the Workers deploy" : "Put by the owner"}; read only by those roles."
}

data "aws_iam_policy_document" "source_secret" {
  for_each = local.source_secrets
  statement {
    sid       = "OnlyItsLanesRead"
    effect    = "Deny"
    actions   = ["secretsmanager:GetSecretValue"]
    resources = ["*"]
    principals {
      type        = "*"
      identifiers = ["*"]
    }
    condition {
      test     = "ArnNotEquals"
      variable = "aws:PrincipalArn"
      values = concat(
        [for id in each.value.lanes : aws_iam_role.lane[id].arn],
        [for id in each.value.lanes : aws_iam_role.task_lane[id].arn if contains(keys(local.task_lanes), id)],
        each.value.code_server ? [aws_iam_role.code_server.arn] : [],
        each.value.load ? [aws_iam_role.load.arn] : [],
        # The staff task's own map-edit writer token (contract staff.map_edit_write_slot): its execution role injects it.
        each.value.slot == local.contract.staff.map_edit_write_slot ? ["arn:aws:iam::${local.contract.account.id}:role/${local.project}-staff-execution"] : [],
        each.value.data_api ? [aws_iam_role.data_api_execution.arn] : [],
        # The members' import task asks an old business's standing with the same key, and the daily standing run every
        # business's.
        each.value.member_api ? [aws_iam_role.member_api_execution.arn, "arn:aws:iam::${local.contract.account.id}:role/${local.project}-identity-member_import-execution", aws_iam_role.member_standing.arn] : [],
        each.value.gongzzang ? [aws_iam_role.gongzzang_execution.arn] : [],
      )
    }
  }
}

resource "aws_secretsmanager_secret_policy" "source" {
  for_each            = local.source_secrets
  secret_arn          = aws_secretsmanager_secret.source[each.key].arn
  policy              = data.aws_iam_policy_document.source_secret[each.key].json
  block_public_policy = true
}

data "aws_iam_policy_document" "lambda_assume" {
  statement {
    actions = ["sts:AssumeRole"]
    principals {
      type        = "Service"
      identifiers = ["lambda.amazonaws.com"]
    }
    condition {
      test     = "StringEquals"
      variable = "aws:SourceAccount"
      values   = [local.contract.account.id]
    }
  }
}

resource "aws_iam_role" "r2_vend" {
  name                 = local.vendor_name
  assume_role_policy   = data.aws_iam_policy_document.lambda_assume.json
  permissions_boundary = local.workload_boundary
}

resource "aws_cloudwatch_log_group" "r2_vend" {
  name              = "/aws/lambda/${local.vendor_name}"
  retention_in_days = local.contract.logs.retention_days
}

# The vendor alone reads the minting token.
data "aws_iam_policy_document" "r2_vend" {
  statement {
    sid       = "ReadTheMintingToken"
    actions   = ["secretsmanager:GetSecretValue"]
    resources = [aws_secretsmanager_secret.r2_mint_token.arn]
  }
  statement {
    sid       = "WriteItsLog"
    actions   = ["logs:CreateLogStream", "logs:PutLogEvents"]
    resources = ["${aws_cloudwatch_log_group.r2_vend.arn}:*"]
  }
  # The Basin table each bake lane still serves, and nothing else of the Lakekeeper stack's parameters.
  dynamic "statement" {
    for_each = local.basin_on ? [local.basin_parameter] : []
    content {
      sid       = "ReadTheServedBasinTables"
      actions   = ["ssm:GetParameter"]
      resources = ["${local.lakekeeper_parameters}/basin/served_tables"]
    }
  }
}

resource "aws_iam_role_policy" "r2_vend" {
  name   = "vend"
  role   = aws_iam_role.r2_vend.id
  policy = data.aws_iam_policy_document.r2_vend.json
}

# The vendor's code and its lanes, one package: the lanes are data that grows with every lane, and Lambda holds at most
# 4 KB of environment (2026-11-28, W109e: eleven lanes measured 4,744 bytes and the update was refused). A new package
# is a new version, so every alias moves with it, as it did when the lanes were an environment variable.
data "archive_file" "r2_vend" {
  type        = "zip"
  output_path = "${path.module}/.build/r2-vend.zip"
  dynamic "source" {
    for_each = { for name in fileset("${path.module}/r2-vend", "*.py") : name => file("${path.module}/r2-vend/${name}") }
    content {
      filename = source.key
      content  = source.value
    }
  }
  source {
    filename = "lanes.json"
    content  = jsonencode(local.vendor_lanes)
  }
}

resource "aws_lambda_function" "r2_vend" {
  function_name    = local.vendor_name
  description      = "Vends a lane's R2 temporary credentials on its own prefixes."
  role             = aws_iam_role.r2_vend.arn
  runtime          = "python3.14"
  architectures    = ["arm64"]
  handler          = "vend.handler"
  filename         = data.archive_file.r2_vend.output_path
  source_code_hash = data.archive_file.r2_vend.output_base64sha256
  publish          = true
  timeout          = 60
  memory_size      = 128
  environment {
    variables = {
      MINT_SECRET             = aws_secretsmanager_secret.r2_mint_token.name
      BUCKET                  = local.lakehouse_bucket
      TILE_DERIVATIVES_BUCKET = local.tile_bucket
      CREDENTIAL_TTL_SECONDS  = tostring(local.collect.credential_ttl_seconds)
      BASIN_PARAMETER         = local.basin_on ? local.basin_parameter : ""
    }
  }
  logging_config {
    log_format = "Text"
    log_group  = aws_cloudwatch_log_group.r2_vend.name
  }
  depends_on = [aws_iam_role_policy.r2_vend]
}

# A lane is its alias: the vendor reads the lane from the alias it was invoked through.
resource "aws_lambda_alias" "lane" {
  for_each         = local.collect.lanes
  name             = each.key
  function_name    = aws_lambda_function.r2_vend.function_name
  function_version = aws_lambda_function.r2_vend.version
}

resource "aws_lambda_alias" "by_pnu_smoke" {
  name             = local.by_pnu_smoke
  function_name    = aws_lambda_function.r2_vend.function_name
  function_version = aws_lambda_function.r2_vend.version
}

resource "aws_lambda_alias" "check_r2_list" {
  name             = local.check_r2_list
  function_name    = aws_lambda_function.r2_vend.function_name
  function_version = aws_lambda_function.r2_vend.version
}

# A lane's run role, under the contract's run path, the only one Dagster may pass (dagster.tf): it may invoke its own alias, read the
# foundation database's runtime secret and its own source keys, nothing else. Its R2 rights are the vendor's credentials'.
resource "aws_iam_role" "lane" {
  for_each             = local.collect.lanes
  name                 = "${local.project}-${local.lane_role_suffix[each.key]}"
  path                 = local.contract.ecs.run_role_path
  assume_role_policy   = data.aws_iam_policy_document.ecs_tasks_assume.json
  permissions_boundary = local.workload_boundary
}

# A lane's places in the work store (work.tf): list, write and delete the prefixes it writes, read the ones it only reads.
# Its run's role takes this, and the role of the task its command runs in, where it has one (task-lanes.tf).
data "aws_iam_policy_document" "lane_work" {
  for_each = local.lane_work
  dynamic "statement" {
    for_each = length(concat(each.value.write, each.value.read)) > 0 ? [concat(each.value.write, each.value.read)] : []
    content {
      sid       = "ListItsWorkPrefixes"
      actions   = ["s3:ListBucket"]
      resources = [local.work_bucket]
      condition {
        test     = "StringLike"
        variable = "s3:prefix"
        values   = [for prefix in statement.value : "${prefix}*"]
      }
    }
  }
  dynamic "statement" {
    for_each = length(each.value.write) > 0 ? [each.value.write] : []
    content {
      sid       = "WriteItsWorkPrefixes"
      actions   = ["s3:AbortMultipartUpload", "s3:DeleteObject", "s3:GetObject", "s3:PutObject"]
      resources = [for prefix in statement.value : "${local.work_bucket}/${prefix}*"]
    }
  }
  dynamic "statement" {
    for_each = length(each.value.read) > 0 ? [each.value.read] : []
    content {
      sid       = "ReadItsWorkPrefixes"
      actions   = ["s3:GetObject"]
      resources = [for prefix in statement.value : "${local.work_bucket}/${prefix}*"]
    }
  }
}

data "aws_iam_policy_document" "lane" {
  for_each                = local.collect.lanes
  source_policy_documents = [data.aws_iam_policy_document.lane_work[each.key].json]
  statement {
    sid       = "AskTheVendorForThisLane"
    actions   = ["lambda:InvokeFunction"]
    resources = [aws_lambda_alias.lane[each.key].arn]
  }
  dynamic "statement" {
    for_each = contains(keys(local.lane_database_secret), each.key) ? [each.key] : []
    content {
      sid       = "ReadTheDatabaseRole"
      actions   = ["secretsmanager:GetSecretValue"]
      resources = [local.lane_database_secret[statement.value]]
    }
  }
  dynamic "statement" {
    for_each = length(each.value.secrets) > 0 ? [each.value.secrets] : []
    content {
      sid       = "ReadItsSourceKeys"
      actions   = ["secretsmanager:GetSecretValue"]
      resources = [for name in statement.value : aws_secretsmanager_secret.source[name].arn]
    }
  }
  # The customer photo copy lane (contract customer_photos.lane): list the copy bucket (customer-photos.tf) and add to
  # it, create-only, so it can neither overwrite nor delete a copy.
  dynamic "statement" {
    for_each = each.key == local.contract.customer_photos.lane ? [aws_s3_bucket.customer_photos.arn] : []
    content {
      sid       = "ListTheCustomerPhotoCopy"
      actions   = ["s3:ListBucket"]
      resources = [statement.value]
    }
  }
  dynamic "statement" {
    for_each = each.key == local.contract.customer_photos.lane ? [aws_s3_bucket.customer_photos.arn] : []
    content {
      sid       = "AddToTheCustomerPhotoCopy"
      actions   = ["s3:PutObject"]
      resources = ["${statement.value}/*"]
      condition {
        test     = "StringEquals"
        variable = "s3:if-none-match"
        values   = ["*"]
      }
    }
  }
  # Its catalog client: its own client's parameters and the catalog's address, in one GetParameters, and the decryption
  # of its own client secret alone, through SSM (the parameters' key hands the run roles' decryption to their IAM,
  # infra/aws-lakekeeper/parameters.tf DelegateTheRunRoles).
  dynamic "statement" {
    for_each = contains(keys(local.lakekeeper_lanes), each.key) ? [each.key] : []
    content {
      sid       = "ReadItsCatalogClient"
      actions   = ["ssm:GetParameters"]
      resources = concat([for field in ["client_id", "client_secret"] : "${local.lakekeeper_parameters}/principal/${statement.value}/${field}"], local.lakekeeper_catalog)
    }
  }
  dynamic "statement" {
    for_each = contains(keys(local.lakekeeper_lanes), each.key) ? [each.key] : []
    content {
      sid       = "DecryptItsClientSecret"
      actions   = ["kms:Decrypt"]
      resources = ["arn:aws:kms:${local.contract.region}:${local.contract.account.id}:key/*"]
      condition {
        test     = "StringEquals"
        variable = "kms:ViaService"
        values   = ["ssm.${local.contract.region}.amazonaws.com"]
      }
      condition {
        test     = "StringEquals"
        variable = "kms:EncryptionContext:PARAMETER_ARN"
        values   = ["${local.lakekeeper_parameters}/principal/${statement.value}/client_secret"]
      }
    }
  }
  # A lane that reads snapshots restored for its run (restored_database.py): it restores those
  # shared snapshots into the platform database's subnet group, and names, tags, re-passwords and deletes only the
  # instances under the restored prefix; it reads the platform instance's network and lists instances to sweep.
  dynamic "statement" {
    for_each = try(each.value.restored_databases, null) == null ? [] : [each.value.restored_databases]
    content {
      sid     = "RestoreItsSnapshots"
      actions = ["rds:RestoreDBInstanceFromDBSnapshot"]
      resources = concat([for each in statement.value : each.snapshot], [
        local.restored_instances,
        "${local.rds_arn}:subgrp:${local.database.identifier}",
        "${local.rds_arn}:og:*",
        "${local.rds_arn}:pg:*",
        # The snapshot keeps its own account's option group, which the restore is authorized against (run
        # 30ad69c0 2026-12-18: AccessDenied on <owner>:og:default:postgres-18); groups hold no data.
        "${join(":", slice(split(":", statement.value.source.snapshot), 0, 5))}:og:*",
        "${join(":", slice(split(":", statement.value.source.snapshot), 0, 5))}:pg:*",
      ])
    }
  }
  dynamic "statement" {
    for_each = try(each.value.restored_databases, null) == null ? [] : [1]
    content {
      sid       = "ChangeAndDeleteWhatItRestores"
      actions   = ["rds:AddTagsToResource", "rds:DeleteDBInstance", "rds:ModifyDBInstance"]
      resources = [local.restored_instances]
    }
  }
  dynamic "statement" {
    for_each = try(each.value.restored_databases, null) == null ? [] : [1]
    content {
      sid       = "ListTheDatabases"
      actions   = ["rds:DescribeDBInstances"]
      resources = ["*"]
    }
  }
  # The snapshot's key, which its owner opened to this account (its key policy); RDS re-encrypts the restored
  # instance under this account's own aws/rds key.
  dynamic "statement" {
    for_each = try(each.value.restored_databases, null) == null ? [] : [each.value.restored_databases]
    content {
      sid       = "UseTheSnapshotsKey"
      actions   = ["kms:CreateGrant", "kms:Decrypt", "kms:DescribeKey", "kms:GenerateDataKey*", "kms:ReEncrypt*"]
      resources = distinct([for each in statement.value : each.snapshot_key])
    }
  }
  # A lane that hands its copies on (restored_database.hand_off, contract member_import): it writes their addresses to
  # that task's source secret and starts and follows its state machine, nothing else of it; only while that task is active.
  dynamic "statement" {
    for_each = try(each.value.handoff, null) == null || !try(local.contract[each.value.handoff.to].active, true) ? [] : [local.contract[each.value.handoff.to]]
    content {
      sid       = "HandTheCopiesOn"
      actions   = ["secretsmanager:PutSecretValue"]
      resources = ["arn:aws:secretsmanager:${local.contract.region}:${local.contract.account.id}:secret:${statement.value.source_secret}-*"]
    }
  }
  dynamic "statement" {
    for_each = try(each.value.handoff, null) == null || !try(local.contract[each.value.handoff.to].active, true) ? [] : [local.contract[each.value.handoff.to]]
    content {
      sid       = "StartTheTaskItHandsTo"
      actions   = ["states:StartExecution"]
      resources = ["arn:aws:states:${local.contract.region}:${local.contract.account.id}:stateMachine:${statement.value.launcher}"]
    }
  }
  dynamic "statement" {
    for_each = try(each.value.handoff, null) == null || !try(local.contract[each.value.handoff.to].active, true) ? [] : [local.contract[each.value.handoff.to]]
    content {
      sid       = "FollowIt"
      actions   = ["states:DescribeExecution"]
      resources = ["arn:aws:states:${local.contract.region}:${local.contract.account.id}:execution:${statement.value.launcher}:*"]
    }
  }
}

locals {
  rds_arn = "arn:aws:rds:${local.contract.region}:${local.contract.account.id}"
  # The instances a lane may restore and delete (restored_database.PREFIX), and the lanes that restore one.
  restored_instances = "${local.rds_arn}:db:${local.project}-restored-*"
  restored_lanes     = { for id, lane in local.collect.lanes : id => lane if try(lane.restored_databases, null) != null }
}

resource "aws_iam_role_policy" "lane" {
  for_each = local.collect.lanes
  name     = "lane"
  role     = aws_iam_role.lane[each.key].id
  policy   = data.aws_iam_policy_document.lane[each.key].json
}

output "credential_vendor" {
  value = aws_lambda_function.r2_vend.function_name
}

output "credential_vendor_secrets" {
  value = [aws_secretsmanager_secret.r2_mint_token.name]
}

output "source_secrets" {
  value = { for name, slot in aws_secretsmanager_secret.source : name => slot.name }
}

output "lane_roles" {
  value = { for id, role in aws_iam_role.lane : id => role.arn }
}
