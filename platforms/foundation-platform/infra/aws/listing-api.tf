# The domain-2 listing API (contract listing_api): one always-on task of two containers, after
# the data API's shape (data-api.tf):
#   api          foundation-listing-api on api_port, from the release's code-location image, which carries
#                its DuckDB build and extensions. Listings it reads from the store as its own database role; the places
#                they stand on from the lakehouse, as its own catalog principal (select on the tables its contract
#                names; infra/aws-lakekeeper identity.tf services).
#   cloudflared  the tunnel infra/identity-edge makes, healthy only while connected.
# The tunnel is the public's one way in; the contract's internal callers reach the port (internal-apis.tf).

locals {
  listing_api         = local.contract.listing_api
  listing_api_service = local.listing_api.service
  # The prefixes of the naming contract's upload, photo and marker key forms (the part before their first {…}).
  listing_photo_heads         = { for name, form in jsondecode(file("${path.module}/../../config/naming.contract.json")).areas.media.forms : name => regex("^[^{]*", form) }
  listing_photo_prefixes      = [for form in ["listing_photo_upload", "listing_photo", "listing_photo_public"] : local.listing_photo_heads[form]]
  listing_photo_marker_prefix = local.listing_photo_heads.listing_photo_public
  listing_photo_purge         = local.listing_api.photo_purge
  # What a photo's key is purged at: each display size of a listing photo (r2-connections parcel_media.marked, the
  # gateway's sizedPhoto) on each photo host as the front door names them (infra/cdn photos.tf photo_hosts); a URL is
  # a prefix and the key.
  listing_photo_media = jsondecode(file("${path.module}/../../config/r2-connections.contract.json"))
  listing_photo_hosts = sort(distinct([
    jsondecode(file("${path.module}/../../config/cdn-front-door.contract.json")).doors.catalog.origin_hostname,
    local.listing_photo_media.parcel_by_pnu_gateway.section_packs.preview_worker.public_hostname,
  ]))
  listing_photo_purge_prefixes = flatten([for host in local.listing_photo_hosts : [
    for format in local.listing_photo_media.parcel_media.display.formats : [
      for width in local.listing_photo_media.parcel_media.display.widths :
      "https://${host}/${local.listing_photo_media.parcel_media.marked.sized_prefix}width=${width},fit=${local.listing_photo_media.parcel_media.display.fit},format=${format.format},metadata=${local.listing_photo_media.parcel_media.display.metadata}/"
      if width <= try(format.max_width, width)
    ]
  ]])
  listing_api_logs = {
    logDriver = "awslogs"
    options = {
      awslogs-group         = aws_cloudwatch_log_group.listing_api.name
      awslogs-region        = local.contract.region
      awslogs-stream-prefix = local.listing_api_service.log_prefix
    }
  }
  # The listing API principal's catalog client (infra/aws-lakekeeper parameters.tf), under the names the publisher's
  # catalog settings read, as the data API's (data-api.tf data_api_catalog).
  listing_api_catalog = merge(
    { for field, name in { client_id = "CLIENT_ID", client_secret = "CLIENT_SECRET" } : "FOUNDATION_PLATFORM_LAKEHOUSE_CATALOG_${name}" => "${local.lakekeeper_parameters}/principal/${local.listing_api.catalog_principal}/${field}" },
    { for field, name in { token_uri = "CATALOG_CLIENT_TOKEN_URI", scope = "CATALOG_CLIENT_SCOPE", catalog_uri = "CATALOG_URI", warehouse = "WAREHOUSE" } : "FOUNDATION_PLATFORM_LAKEHOUSE_${name}" => "${local.lakekeeper_parameters}/catalog/${field}" },
  )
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

resource "aws_cloudwatch_metric_alarm" "listing_photo_purge_dead" {
  alarm_name          = "${local.project}-listing-photo-purge-dead"
  alarm_description   = "A listing photo's purge failed ${local.listing_photo_purge.max_receives} times: Cloudflare may still serve a photo no published listing names. Log group ${local.listing_api.task.log_group}."
  namespace           = "AWS/SQS"
  metric_name         = "ApproximateNumberOfMessagesVisible"
  dimensions          = { QueueName = aws_sqs_queue.listing_photo_purge_dead.name }
  statistic           = "Maximum"
  period              = 300
  evaluation_periods  = 1
  threshold           = 0
  comparison_operator = "GreaterThanThreshold"
  treat_missing_data  = "notBreaching"
}

resource "aws_cloudwatch_log_group" "listing_api" {
  name              = local.listing_api.task.log_group
  retention_in_days = local.contract.logs.retention_days
}

# Execution: pull, write its log, inject its database password, the tunnel token, its catalog client, the platform
# project's id (the audience of a member's token) and the photo purge token.
resource "aws_iam_role" "listing_api_execution" {
  name                 = local.contract.listing_api.task.execution_role
  assume_role_policy   = data.aws_iam_policy_document.ecs_tasks_assume.json
  permissions_boundary = local.workload_boundary
}

resource "aws_iam_role_policy_attachment" "listing_api_execution" {
  role       = aws_iam_role.listing_api_execution.name
  policy_arn = "arn:aws:iam::aws:policy/service-role/AmazonECSTaskExecutionRolePolicy"
}

data "aws_iam_policy_document" "listing_api_execution" {
  statement {
    sid     = "InjectItsSecrets"
    actions = ["secretsmanager:GetSecretValue"]
    resources = [data.aws_secretsmanager_secret.foundation_listing.arn, data.aws_secretsmanager_secret.listing_api_edge.arn,
    aws_secretsmanager_secret.identity_results.arn, data.aws_secretsmanager_secret.listing_photo_purge.arn]
  }
  statement {
    sid       = "InjectItsCatalogClient"
    actions   = ["ssm:GetParameters"]
    resources = values(local.listing_api_catalog)
  }
  statement {
    sid       = "InjectItsSecretForTheMemberApi"
    actions   = ["ssm:GetParameters"]
    resources = [aws_ssm_parameter.member_listing_caller.arn]
  }
}

# The task's own role: the API asks the R2 credential vendor for its photo keys through its own alias, and sends and
# takes the keys of photos to purge.
resource "aws_lambda_alias" "listing_photos" {
  name             = local.listing_api.photos.vend_alias
  function_name    = aws_lambda_function.r2_vend.function_name
  function_version = aws_lambda_function.r2_vend.version
}

resource "aws_iam_role" "listing_api" {
  name                 = local.contract.listing_api.task.role
  assume_role_policy   = data.aws_iam_policy_document.ecs_tasks_assume.json
  permissions_boundary = local.workload_boundary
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

resource "aws_iam_role_policy" "listing_api" {
  name   = "listing-api"
  role   = aws_iam_role.listing_api.id
  policy = data.aws_iam_policy_document.listing_api.json
}

resource "aws_iam_role_policy" "listing_api_execution" {
  name   = "listing-api-execution"
  role   = aws_iam_role.listing_api_execution.id
  policy = data.aws_iam_policy_document.listing_api_execution.json
}

# In, the internal callers' alone (internal-apis.tf); out, cloudflared's edge port (QUIC on UDP, HTTP/2 on TCP). The tasks' group gives it HTTPS out, the
# catalog's port and the database's.
resource "aws_security_group" "listing_api" {
  name        = local.listing_api.task.security_group
  description = "Listing API task: the tunnel out, nothing in"
  vpc_id      = data.aws_vpc.platform.id
}

resource "aws_vpc_security_group_egress_rule" "listing_api_tunnel" {
  for_each          = toset(["tcp", "udp"])
  security_group_id = aws_security_group.listing_api.id
  ip_protocol       = each.key
  from_port         = local.tunnel_edge_port
  to_port           = local.tunnel_edge_port
  cidr_ipv4         = "0.0.0.0/0"
}

resource "aws_ecs_task_definition" "listing_api" {
  family                   = local.listing_api.task.family
  requires_compatibilities = ["FARGATE"]
  network_mode             = "awsvpc"
  cpu                      = local.listing_api_service.size.cpu
  memory                   = local.listing_api_service.size.memory
  execution_role_arn       = aws_iam_role.listing_api_execution.arn
  task_role_arn            = aws_iam_role.listing_api.arn
  runtime_platform {
    cpu_architecture        = "ARM64"
    operating_system_family = "LINUX"
  }
  container_definitions = jsonencode([
    {
      name      = "api"
      image     = var.dagster_image
      essential = true
      command   = ["/opt/foundation-platform/release/foundation-listing-api"]
      # The password reaches sqlx as PGPASSWORD (the URL names none), as the staff task's (staff.tf).
      environment = [
        { name = "FOUNDATION_PLATFORM_LISTING_API_LISTEN", value = "0.0.0.0:${local.listing_api_service.api_port}" },
        { name = "FOUNDATION_PLATFORM_LISTING_API_DB_MAX_CONNECTIONS", value = tostring(local.contract.database.connection_budget.clients.listing_api.per_task) },
        { name = "FOUNDATION_PLATFORM_LISTING_API_DATABASE_URL", value = "postgres://${local.foundation.listing_username}@${data.aws_db_instance.platform.address}:${data.aws_db_instance.platform.port}/${local.foundation.name}?sslmode=require&application_name=foundation-listing-api" },
        { name = "FOUNDATION_PLATFORM_LAKEHOUSE_CATALOG_PROVIDER", value = "iceberg_rest" },
        # Writes: a member's token is verified against the public issuer, and the member API answers who they are and
        # which offices they hold, as the member task verifies (member-api.tf).
        { name = "FOUNDATION_PLATFORM_LISTING_API_OIDC_ISSUER", value = "${local.identity_issuer.scheme}://${local.identity_issuer.host}" },
        { name = "FOUNDATION_PLATFORM_LISTING_API_MEMBER_API_URL", value = local.internal_urls["member_api"] },
        # Places: each listing's PNUs asked of the data API's place lookup through the API edge, as the products read it.
        { name = "FOUNDATION_PLATFORM_LISTING_API_DATA_API_URL", value = "https://${local.contract.api_edge.hostname}" },
        # Photo uploads: the vendor's keys through the task's own alias.
        { name = "FOUNDATION_PLATFORM_LISTING_API_PHOTO_VENDOR", value = aws_lambda_function.r2_vend.function_name },
        { name = "FOUNDATION_PLATFORM_LISTING_API_PHOTO_VENDOR_ALIAS", value = aws_lambda_alias.listing_photos.name },
        # Photo purges: the queue, the zone and the URL prefixes of a key.
        { name = "FOUNDATION_PLATFORM_LISTING_API_PHOTO_PURGE_QUEUE", value = aws_sqs_queue.listing_photo_purge.url },
        { name = "FOUNDATION_PLATFORM_LISTING_API_PHOTO_PURGE_ZONE", value = local.contract.ci.cloudflare.zones["perfectory.io"] },
        { name = "FOUNDATION_PLATFORM_LISTING_API_PHOTO_PURGE_PREFIXES", value = jsonencode(local.listing_photo_purge_prefixes) },
      ]
      secrets = concat(
        [{ name = "PGPASSWORD", valueFrom = "${data.aws_secretsmanager_secret.foundation_listing.arn}:password::" }],
        [for name, parameter in local.listing_api_catalog : { name = name, valueFrom = parameter }],
        [
          # Its bearer on the member API's routes only it asks (member-api.tf member_listing_caller).
          { name = "FOUNDATION_PLATFORM_LISTING_API_MEMBER_CALLER", valueFrom = aws_ssm_parameter.member_listing_caller.arn },
          { name = "FOUNDATION_PLATFORM_LISTING_API_OIDC_AUDIENCE", valueFrom = "${aws_secretsmanager_secret.identity_results.arn}:listing_api_audience::" },
          { name = "FOUNDATION_PLATFORM_EDGE_CACHE_WRITER_TOKEN", valueFrom = data.aws_secretsmanager_secret.listing_photo_purge.arn },
        ],
      )
      # The health route, which reads nothing.
      healthCheck      = merge(local.health_check, { command = ["CMD", "bash", "-c", format(local.http_health, local.listing_api_service.api_port, "/healthz")], startPeriod = 15 })
      logConfiguration = local.listing_api_logs
    },
    {
      name        = "cloudflared"
      image       = local.identity_images.cloudflared
      essential   = true
      command     = ["tunnel", "--no-autoupdate", "run"]
      environment = local.tunnel_environment
      secrets     = [{ name = "TUNNEL_TOKEN", valueFrom = "${data.aws_secretsmanager_secret.listing_api_edge.arn}:tunnel_token::" }]
      dependsOn   = [{ containerName = "api", condition = "HEALTHY" }]
      # Healthy only while the tunnel holds a connection to the edge, as the identity task's (identity.tf).
      healthCheck      = merge(local.health_check, { command = ["CMD", "/usr/local/bin/cloudflared", "tunnel", "--metrics", local.tunnel_metrics, "ready"], startPeriod = 30 })
      logConfiguration = local.listing_api_logs
    },
  ])
}

resource "aws_ecs_service" "listing_api" {
  name             = local.listing_api_service.name
  cluster          = aws_ecs_cluster.platform.id
  task_definition  = aws_ecs_task_definition.listing_api.arn
  desired_count    = local.listing_api_service.scaling.min_tasks
  launch_type      = "FARGATE"
  platform_version = "LATEST"
  propagate_tags   = "SERVICE"
  # A new task may start beside the old, since the store and the lakehouse are its only state.
  deployment_minimum_healthy_percent = 100
  deployment_maximum_percent         = 200
  deployment_circuit_breaker {
    enable   = local.deployment_circuit_breaker.enable
    rollback = local.deployment_circuit_breaker.rollback
  }
  # The NAT's zone, as the one-off tasks (network.egress): no traffic crosses zones.
  network_configuration {
    subnets          = local.egress_subnets
    security_groups  = [data.aws_security_group.tasks.id, aws_security_group.listing_api.id]
    assign_public_ip = false
  }
  # The internal callers' private name for it (internal-apis.tf).
  service_registries {
    registry_arn = aws_service_discovery_service.internal["listing_api"].arn
  }
  wait_for_steady_state = true
  # The identity configuration writes the results' <service>_audience its task reads; it runs first.
  depends_on = [aws_iam_role_policy.listing_api_execution, aws_iam_role_policy.listing_api, terraform_data.identity_config]
  # Application Auto Scaling owns the count (autoscaling.tf).
  lifecycle {
    ignore_changes = [desired_count]
  }
}
