# The domain-2 listing API (contract listing_api): one always-on task of two containers, after
# the data API's shape (data-api.tf):
#   api          foundation-listing-api on api_port, from the release's code-location image. Listings it reads from the
#                store as its own database role; the places they stand on from the data API and the served documents.
#   cloudflared  the tunnel infra/identity-edge makes, healthy only while connected.
# The tunnel is the public's one way in; the services that call it reach the port (internal-apis.tf).

locals {
  listing_api         = local.contract.listing_api
  listing_api_service = jsondecode(file("${path.module}/../../services/foundation-listing-api/service.json"))
  listing_api_calls   = jsondecode(file("${path.module}/../../services/foundation-listing-api/calls.json"))
  # The prefixes of the naming contract's upload, photo and marker key forms (the part before their first {…}).
  listing_photo_heads         = { for name, form in jsondecode(file("${path.module}/../../config/naming.contract.json")).areas.media.forms : name => regex("^[^{]*", form) }
  listing_photo_prefixes      = [for form in ["listing_photo_upload", "listing_photo", "listing_photo_public"] : local.listing_photo_heads[form]]
  listing_photo_marker_prefix = local.listing_photo_heads.listing_photo_public
  listing_photo_purge         = local.listing_api.photo_purge
  # What a photo's key is purged at, on each photo host as the front door names them (infra/cdn photos.tf photo_hosts):
  # each display size of a listing photo (r2-connections parcel_media.marked, the gateway's sizedPhoto), and the key
  # itself, with which every size Cloudflare made of a public file goes
  # (https://developers.cloudflare.com/images/transform-images/transform-via-url/). A URL is a prefix and the key.
  listing_photo_media = jsondecode(file("${path.module}/../../config/r2-connections.contract.json"))
  listing_photo_hosts = sort(distinct([
    jsondecode(file("${path.module}/../../config/cdn-front-door.contract.json")).doors.catalog.origin_hostname,
    local.listing_photo_media.parcel_by_pnu_gateway.section_packs.preview_worker.public_hostname,
  ]))
  listing_photo_purge_prefixes = flatten([for host in local.listing_photo_hosts : ["https://${host}/", [
    for format in local.listing_photo_media.parcel_media.display.formats : [
      for width in local.listing_photo_media.parcel_media.display.widths :
      "https://${host}/${local.listing_photo_media.parcel_media.marked.sized_prefix}width=${width},fit=${local.listing_photo_media.parcel_media.display.fit},format=${format.format},metadata=${local.listing_photo_media.parcel_media.display.metadata}/"
      if width <= try(format.max_width, width)
    ]
  ]]])
}

# The tunnel's token, in the secret
# infra/identity-edge makes (listing-api-edge.tf, contract listing_api.edge_secret), by its full ARN, as the identity and
# staff tasks name theirs (identity.tf, staff.tf): the task named it by its ARN without the random suffix and Secrets
# Manager refused the execution role (prod-check aws-describe 2026-12-17: AccessDenied however the policy named it).
data "aws_secretsmanager_secret" "listing_api_edge" {
  name = local.listing_api.edge_secret
}

# The photo purge token, which infra/cloudflare-tokens makes and lets this task's execution role read, by its full ARN.
data "aws_secretsmanager_secret" "listing_photo_purge" {
  name = local.contract.ci.cloudflare.tokens.photo_purge_secret
}

# The keys of photos to purge (contract listing_api.photo_purge): SQS's own encryption, a dead letter queue after
# max_receives receives, whose depth tells the alarm topic.
resource "aws_sqs_queue" "listing_photo_purge_dead" {
  name                      = local.listing_photo_purge.dead_letter_queue
  message_retention_seconds = local.listing_photo_purge.dead_letter_days * 86400
  sqs_managed_sse_enabled   = true
}

resource "aws_sqs_queue" "listing_photo_purge" {
  name                       = local.listing_photo_purge.queue
  delay_seconds              = local.listing_photo_purge.delay_seconds
  receive_wait_time_seconds  = local.listing_photo_purge.wait_seconds
  visibility_timeout_seconds = local.listing_photo_purge.visibility_seconds
  sqs_managed_sse_enabled    = true
  redrive_policy = jsonencode({
    deadLetterTargetArn = aws_sqs_queue.listing_photo_purge_dead.arn
    maxReceiveCount     = local.listing_photo_purge.max_receives
  })
}

module "listing_photo_purge_dead" {
  source = "../alarm"
  name   = "${local.project}-listing-photo-purge-dead"
  broken = "내린 매물의 사진이 아직 보일 수 있음: 지우기가 ${local.listing_photo_purge.max_receives}번 실패함"
  look   = "${module.listing_api.log_group} 와 큐 ${aws_sqs_queue.listing_photo_purge_dead.name}"
  act    = "까닭을 고친 뒤 그 큐의 것을 다시 보냄"
  told   = "slack"
  watch = {
    of = {
      namespace  = "AWS/SQS", metric = "ApproximateNumberOfMessagesVisible"
      dimensions = { QueueName = aws_sqs_queue.listing_photo_purge_dead.name }, statistic = "Maximum", period = 300
    }
    over    = 0
    periods = 1
    missing = "notBreaching"
  }
}

# Taken as they are, not made anew: one deploy later these go.
moved {
  from = aws_cloudwatch_metric_alarm.listing_photo_purge_dead
  to   = module.listing_photo_purge_dead.aws_cloudwatch_metric_alarm.this
}

# The task's own role: the API asks the R2 credential vendor for its photo keys through its own alias, and sends and
# takes the keys of photos to purge.
resource "aws_lambda_alias" "listing_photos" {
  name             = local.listing_api.photos.vend_alias
  function_name    = aws_lambda_function.r2_vend.function_name
  function_version = aws_lambda_function.r2_vend.version
}

data "aws_iam_policy_document" "listing_api" {
  statement {
    sid       = "AskTheVendorForThePhotoKeys"
    actions   = ["lambda:InvokeFunction"]
    resources = [aws_lambda_alias.listing_photos.arn]
  }
  statement {
    sid       = "PurgeThePhotosNoLongerShown"
    actions   = ["sqs:SendMessage", "sqs:ReceiveMessage", "sqs:DeleteMessage", "sqs:ChangeMessageVisibility"]
    resources = [aws_sqs_queue.listing_photo_purge.arn]
  }
}

# A lane told the queue sends it the keys of the files whose copies are to go.
resource "aws_iam_role_policy" "lane_purge" {
  for_each = { for id, lane in local.collect.lanes : id => lane if contains(keys(try(lane.environment, {})), "PURGE_QUEUE") }
  name     = "purge-files"
  role     = aws_iam_role.lane[each.key].id
  policy   = data.aws_iam_policy_document.lane_purge.json
}

data "aws_iam_policy_document" "lane_purge" {
  statement {
    sid       = "PurgeFiles"
    actions   = ["sqs:SendMessage"]
    resources = [aws_sqs_queue.listing_photo_purge.arn]
  }
}

# The service: everything one of ours has is its module's (../service), and its folder's service.json says the rest.
module "listing_api" {
  source            = "../service"
  name              = "listing-api"
  service           = local.listing_api_service
  platform          = local.service_platform
  group_description = "Listing API task: the tunnel out, nothing in"
  image             = var.dagster_image
  health            = local.health_commands["listing-api"]
  database = {
    url      = "postgres://${local.foundation.listing_username}@${data.aws_db_instance.platform.address}:${data.aws_db_instance.platform.port}/${local.foundation.name}?sslmode=verify-full&application_name=foundation-listing-api"
    password = "${data.aws_secretsmanager_secret.foundation_listing.arn}:password::"
  }
  # Each by its private name (internal-apis.tf); one with a dot is a host outside.
  calls = { for called in local.listing_api_calls : called => local.internal_urls[replace(called, "-", "_")] if !strcontains(called, ".") }
  environment = {
    # Writes: a member's token is verified against the public issuer, and the member API answers who they are and which
    # offices they hold, as the member task verifies (member-api.tf).
    FOUNDATION_PLATFORM_LISTING_API_OIDC_ISSUER = "${local.identity_issuer.scheme}://${local.identity_issuer.host}"
    # Photo uploads: the vendor's keys through the task's own alias.
    FOUNDATION_PLATFORM_LISTING_API_PHOTO_VENDOR       = aws_lambda_function.r2_vend.function_name
    FOUNDATION_PLATFORM_LISTING_API_PHOTO_VENDOR_ALIAS = aws_lambda_alias.listing_photos.name
    # Photo purges: the queue, the zone and the URL prefixes of a key.
    FOUNDATION_PLATFORM_LISTING_API_PHOTO_PURGE_QUEUE    = aws_sqs_queue.listing_photo_purge.url
    FOUNDATION_PLATFORM_LISTING_API_PHOTO_PURGE_ZONE     = local.contract.ci.cloudflare.zones["perfectory.io"]
    FOUNDATION_PLATFORM_LISTING_API_PHOTO_PURGE_PREFIXES = jsonencode(local.listing_photo_purge_prefixes)
  }
  secrets = {
    # Its bearer on the member API's routes only it asks when its role's token is not taken (member-api.tf member_listing_caller).
    FOUNDATION_PLATFORM_LISTING_API_MEMBER_CALLER = aws_ssm_parameter.member_listing_caller.arn
    FOUNDATION_PLATFORM_LISTING_API_OIDC_AUDIENCE = "${aws_secretsmanager_secret.identity_results.arn}:listing_api_audience::"
    # The staff project, for the console's staff routes alone (contract identity.audiences).
    FOUNDATION_PLATFORM_LISTING_API_STAFF_AUDIENCE = "${aws_secretsmanager_secret.identity_results.arn}:project_id::"
    FOUNDATION_PLATFORM_EDGE_CACHE_WRITER_TOKEN    = data.aws_secretsmanager_secret.listing_photo_purge.arn
  }
  execution_statements = [{
    sid = "InjectItsSecretForTheMemberApi", actions = ["ssm:GetParameters"], resources = [aws_ssm_parameter.member_listing_caller.arn]
  }]
  policy   = { json = data.aws_iam_policy_document.listing_api.json }
  tunnel   = { image = local.identity_images.cloudflared, token = "${data.aws_secretsmanager_secret.listing_api_edge.arn}:tunnel_token::" }
  door     = module.doors.services["listing-api"]
  registry = aws_service_discovery_service.internal["listing_api"].arn
  # The identity configuration writes the results' <service>_audience its task reads; it runs first.
  after = [terraform_data.identity_config.id, aws_iam_role_policy.member_caller]
}

# Where each stood before the module; they go in a later deployment.
moved {
  from = aws_cloudwatch_log_group.listing_api
  to   = module.listing_api.aws_cloudwatch_log_group.this
}

moved {
  from = aws_iam_role.listing_api_execution
  to   = module.listing_api.aws_iam_role.execution
}

moved {
  from = aws_iam_role_policy_attachment.listing_api_execution
  to   = module.listing_api.aws_iam_role_policy_attachment.execution
}

moved {
  from = aws_iam_role_policy.listing_api_execution
  to   = module.listing_api.aws_iam_role_policy.execution
}

moved {
  from = aws_iam_role.listing_api
  to   = module.listing_api.aws_iam_role.task
}

moved {
  from = aws_iam_role_policy.listing_api
  to   = module.listing_api.aws_iam_role_policy.task[0]
}

moved {
  from = aws_security_group.listing_api
  to   = module.listing_api.aws_security_group.this
}

moved {
  from = aws_vpc_security_group_egress_rule.listing_api_tunnel
  to   = module.listing_api.aws_vpc_security_group_egress_rule.tunnel
}

moved {
  from = aws_ecs_task_definition.listing_api
  to   = module.listing_api.aws_ecs_task_definition.this
}

moved {
  from = aws_ecs_service.listing_api
  to   = module.listing_api.aws_ecs_service.this
}
