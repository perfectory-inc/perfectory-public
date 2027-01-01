# The domain-1 data API (contract data_api): one always-on task of four
# containers, after the identity service's shape (identity.tf):
#   init         the release's code-location image, `foundation-outbox-publisher init-search-serving` once: takes the
#                DuckDB copy (registry, places, regions, roads) and the engine's snapshot of the names the index lane
#                left in the work store (contract data_api.copy_prefix) and leaves them and the search-only key on the
#                shared volume (config/search-index.contract.json serving_files). It writes no index and reads no catalog.
#   meilisearch  the engine (engine_image, mirrored by digest), started from that snapshot.
#   api          foundation-data-api, once the init succeeded.
#   cloudflared  the tunnel infra/identity-edge makes (data-api-edge.tf), healthy only while connected.
# The public comes by the load balancer (load-balancer.tf) or, until its front sends its paths there, by the tunnel; the
# services that call it reach the port (internal-apis.tf). The index lane fills an engine of its own. Each task holds its
# own engine, so the lane restarts them all after a run that changed names.

locals {
  data_api              = local.contract.data_api
  data_api_service      = jsondecode(file("${path.module}/../../services/foundation-data-api/service.json"))
  data_api_engine_image = "${local.image_mirrors}@${local.versions.container_images[local.data_api.engine_image]}"
  # The shared volume: the code-location image makes the directory its user owns and declares it a VOLUME
  # (orchestration/deploy/Dockerfile.aws), so ECS copies that owner into the task's volume.
  data_api_serving = "/srv/data-api"
  # The snapshot the init leaves and the engine starts from.
  data_api_snapshot   = "${local.data_api_serving}/names.snapshot"
  data_api_engine_url = "http://127.0.0.1:${local.data_api.engine_port}"
}

# The tunnel's secret, which infra/identity-edge makes (data-api-edge.tf): ECS injects a Secrets Manager secret by its
# ARN only (a bare name is read as an SSM parameter; 2026-12-17 the first task failed so), as identity.tf's.
data "aws_secretsmanager_secret" "data_api_tunnel" {
  name = local.data_api.tunnel_secret
}

# The engine's master key, in its source slot (contract data_api.engine_key_source; collect.tf): held by the init and
# the Dagster lane alone (the service gets the search-only key from the init). The snapshot carries the search-only key's
# uid and each engine works the key out under the master key it starts with, so a new version only needs the task to
# start again.
ephemeral "aws_secretsmanager_random_password" "data_api_engine_key" {
  password_length     = 32
  exclude_punctuation = true
}

resource "aws_secretsmanager_secret_version" "data_api_engine_key" {
  secret_id                = aws_secretsmanager_secret.source[local.data_api.engine_key_source].id
  secret_string_wo         = ephemeral.aws_secretsmanager_random_password.data_api_engine_key.random_password
  secret_string_wo_version = 1
}

locals {
  data_api_containers = [
    {
      name      = "meilisearch"
      image     = local.data_api_engine_image
      essential = true
      environment = [
        { name = "MEILI_ENV", value = "production" },
        { name = "MEILI_HTTP_ADDR", value = "127.0.0.1:${local.data_api.engine_port}" },
        { name = "MEILI_DB_PATH", value = "/meili_data/data.ms" },
        { name = "MEILI_IMPORT_SNAPSHOT", value = local.data_api_snapshot },
        { name = "MEILI_NO_ANALYTICS", value = "true" },
      ]
      secrets = [{ name = "MEILI_MASTER_KEY", valueFrom = aws_secretsmanager_secret.source[local.data_api.engine_key_source].arn }]
      # GET /health is the one route the master key does not guard (Meilisearch docs, Master key); the image has curl.
      mountPoints = [{ sourceVolume = "serving", containerPath = local.data_api_serving, readOnly = true }]
      dependsOn   = [{ containerName = "init", condition = "SUCCESS" }]
      healthCheck = { command = ["CMD", "curl", "-fsS", "${local.data_api_engine_url}/health"], interval = 10, timeout = 5, retries = 6, startPeriod = 20 }
    },
    {
      name      = "init"
      image     = var.dagster_image
      essential = false
      command   = ["foundation-outbox-publisher", "init-search-serving"]
      # A blank setting is refused (settings::non_blank): index_sido empty, every 시도, leaves the name unset.
      environment = [for variable in [
        { name = "FOUNDATION_PLATFORM_SEARCH_INDEX_ENGINE_IMAGE", value = local.data_api.engine_image },
        { name = "FOUNDATION_PLATFORM_SEARCH_INDEX_IMPORT_SNAPSHOT", value = local.data_api_snapshot },
        { name = "FOUNDATION_PLATFORM_SEARCH_INDEX_SERVING_DIR", value = local.data_api_serving },
        { name = "FOUNDATION_PLATFORM_SEARCH_INDEX_SIDO", value = local.data_api.index_sido },
        { name = "FOUNDATION_PLATFORM_SEARCH_INDEX_COPY_STORE", value = local.contract.collect.work_store.bucket },
        { name = "FOUNDATION_PLATFORM_SEARCH_INDEX_COPY_REGION", value = local.contract.region },
        { name = "FOUNDATION_PLATFORM_SEARCH_INDEX_COPY_PREFIX", value = local.data_api.copy_prefix },
      ] : variable if trimspace(variable.value) != ""]
      secrets     = [{ name = "FOUNDATION_PLATFORM_SEARCH_INDEX_API_KEY", valueFrom = aws_secretsmanager_secret.source[local.data_api.engine_key_source].arn }]
      mountPoints = [{ sourceVolume = "serving", containerPath = local.data_api_serving }]
    },
  ]
}

# The service: everything one of ours has is its module's (../service), and its folder's service.json says the rest.
module "data_api" {
  source            = "../service"
  name              = "data-api"
  service           = local.data_api_service
  door              = module.doors.services["data-api"]
  platform          = local.service_platform
  group_description = "Data API task: the search engine port from the platform tasks only"
  image             = var.dagster_image
  # The path the edge probe asks too (contract data_api.health): it reads the registry copy, so a deployment whose task
  # cannot answer places and regions never turns healthy and rolls back
  # (2026-12-22: asked the filter attributes, which read no copy, one without a copy passed).
  health = ["CMD", "bash", "-c", format(local.http_health, local.data_api_service.port, local.data_api.health.path)]
  # It takes the index lane's newer copies beside the first while it runs (copy.rs).
  beside = {
    volume     = "serving"
    containers = local.data_api_containers
    mount      = { sourceVolume = "serving", containerPath = local.data_api_serving }
    after      = { containerName = "meilisearch", condition = "HEALTHY" }
  }
  calls = {} # the served documents, outside
  # A blank setting is refused, as the init's: no SIDO is every 시도.
  environment = { for name, value in {
    FOUNDATION_PLATFORM_DATA_API_SEARCH_URL  = local.data_api_engine_url
    FOUNDATION_PLATFORM_DATA_API_SERVING_DIR = local.data_api_serving
    FOUNDATION_PLATFORM_DATA_API_SIDO        = local.data_api.index_sido
    FOUNDATION_PLATFORM_DATA_API_COPY_STORE  = local.contract.collect.work_store.bucket
    FOUNDATION_PLATFORM_DATA_API_COPY_REGION = local.contract.region
    FOUNDATION_PLATFORM_DATA_API_COPY_PREFIX = local.data_api.copy_prefix
    FOUNDATION_PLATFORM_DATA_API_RELEASE     = var.dagster_image
  } : name => value if trimspace(value) != "" }
  secrets  = {}
  policy   = { json = data.aws_iam_policy_document.data_api.json }
  tunnel   = { image = local.identity_images.cloudflared, token = data.aws_secretsmanager_secret.data_api_tunnel.arn }
  registry = aws_service_discovery_service.internal["data_api"].arn
  after    = aws_secretsmanager_secret_version.data_api_engine_key.id
}

# Where each stood before the module; they go in a later deployment.
moved {
  from = aws_cloudwatch_log_group.data_api
  to   = module.data_api.aws_cloudwatch_log_group.this
}

moved {
  from = aws_iam_role.data_api_execution
  to   = module.data_api.aws_iam_role.execution
}

moved {
  from = aws_iam_role_policy_attachment.data_api_execution
  to   = module.data_api.aws_iam_role_policy_attachment.execution
}

moved {
  from = aws_iam_role_policy.data_api_execution
  to   = module.data_api.aws_iam_role_policy.execution
}

moved {
  from = aws_iam_role.data_api
  to   = module.data_api.aws_iam_role.task
}

moved {
  from = aws_iam_role_policy.data_api
  to   = module.data_api.aws_iam_role_policy.task[0]
}

moved {
  from = aws_security_group.data_api
  to   = module.data_api.aws_security_group.this
}

moved {
  from = aws_vpc_security_group_egress_rule.data_api_tunnel
  to   = module.data_api.aws_vpc_security_group_egress_rule.tunnel
}

moved {
  from = aws_ecs_task_definition.data_api
  to   = module.data_api.aws_ecs_task_definition.this
}

moved {
  from = aws_ecs_service.data_api
  to   = module.data_api.aws_ecs_service.this
}

# The task's copy (contract data_api.copy_prefix): the index lane's run role writes it, under the copy prefix of the work
# store (work.tf) alone, and deletes the one its record no longer names; a run that changed the names starts this
# service's new deployment (contract collect lane redeploys), and nothing else of ECS.
resource "aws_iam_role_policy" "data_api_copy_writer" {
  name   = "data-api-copy"
  role   = aws_iam_role.lane[local.data_api.index_lane].id
  policy = data.aws_iam_policy_document.data_api_copy_writer.json
}

data "aws_iam_policy_document" "data_api_copy_writer" {
  statement {
    sid       = "ListTheCopies"
    actions   = ["s3:ListBucket"]
    resources = [local.work_bucket]
    condition {
      test     = "StringLike"
      variable = "s3:prefix"
      values   = ["${local.data_api.copy_prefix}*"]
    }
  }
  statement {
    sid       = "WriteTheCopies"
    actions   = ["s3:AbortMultipartUpload", "s3:DeleteObject", "s3:GetObject", "s3:PutObject"]
    resources = ["${local.work_bucket}/${local.data_api.copy_prefix}*"]
  }
  statement {
    sid       = "RedeployTheService"
    actions   = ["ecs:UpdateService"]
    resources = ["arn:aws:ecs:${local.contract.region}:${local.contract.account.id}:service/${aws_ecs_cluster.platform.name}/${module.data_api.service.name}"]
  }
}

# The nation's files beside the copy (contract data_api.file_lanes): each lane writes its one kind of file of the scope
# all, and no other copy.
resource "aws_iam_role_policy" "data_api_file_writer" {
  for_each = local.data_api.file_lanes
  name     = "data-api-${each.key}"
  role     = aws_iam_role.lane[each.value].id
  policy   = data.aws_iam_policy_document.data_api_file_writer[each.key].json
}

data "aws_iam_policy_document" "data_api_file_writer" {
  for_each = local.data_api.file_lanes
  statement {
    sid       = "ListTheFile"
    actions   = ["s3:ListBucket"]
    resources = [local.work_bucket]
    condition {
      test     = "StringLike"
      variable = "s3:prefix"
      values   = ["${local.data_api.copy_prefix}all/${each.key}*"]
    }
  }
  statement {
    sid       = "WriteTheFile"
    actions   = ["s3:AbortMultipartUpload", "s3:DeleteObject", "s3:GetObject", "s3:PutObject"]
    resources = ["${local.work_bucket}/${local.data_api.copy_prefix}all/${each.key}*"]
  }
}

# The lane that switches the edition (contract collect.serving_edition_lane) looks whether each of those lanes left its files of
# the next one: their records alone. A record that is not there reads as absent, not refused, only with the list.
resource "aws_iam_role_policy" "data_api_edition_reader" {
  name   = "data-api-edition"
  role   = aws_iam_role.lane[local.collect.serving_edition_lane].id
  policy = data.aws_iam_policy_document.data_api_edition_reader.json
}

data "aws_iam_policy_document" "data_api_edition_reader" {
  statement {
    sid       = "ListTheRecords"
    actions   = ["s3:ListBucket"]
    resources = [local.work_bucket]
    condition {
      test     = "StringLike"
      variable = "s3:prefix"
      values   = ["${local.data_api.copy_prefix}all/*"]
    }
  }
  statement {
    sid       = "ReadTheRecords"
    actions   = ["s3:GetObject"]
    resources = ["${local.work_bucket}/${local.data_api.copy_prefix}all/*.json"]
  }
}

# The task's own role: the init and the service read the copies (contract data_api.copy_prefix) and the serving files
# (crate foundation-serving-files) in the work store, nothing else.
data "aws_iam_policy_document" "data_api" {
  statement {
    sid       = "ListTheCopies"
    actions   = ["s3:ListBucket"]
    resources = [local.work_bucket]
    condition {
      test     = "StringLike"
      variable = "s3:prefix"
      values   = ["${local.data_api.copy_prefix}*"]
    }
  }
  statement {
    sid       = "ReadTheCopies"
    actions   = ["s3:GetObject"]
    resources = ["${local.work_bucket}/${local.data_api.copy_prefix}*"]
  }
  statement {
    sid       = "ReadTheServingFiles"
    actions   = ["s3:GetObject"]
    resources = ["${local.work_bucket}/serving/*"]
  }
}
