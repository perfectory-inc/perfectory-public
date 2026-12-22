# The domain-2 listing API (contract listing_api): one always-on task of two containers, after
# the data API's shape (data-api.tf):
#   api          foundation-listing-api on the loopback (api_port), from the release's code-location image, which carries
#                its DuckDB build and extensions. Listings it reads from the store as its own database role; the places
#                they stand on from the lakehouse, as its own catalog principal (select on the tables its contract
#                names; infra/aws-lakekeeper identity.tf services).
#   cloudflared  the tunnel infra/identity-edge makes, healthy only while connected.
# Nothing comes in to the task: the tunnel is its one way in.

locals {
  listing_api         = local.contract.listing_api
  listing_api_service = local.listing_api.service
  # The prefixes of the naming contract's upload, photo and marker key forms (the part before their first {…}).
  listing_photo_heads         = { for name, form in jsondecode(file("${path.module}/../../config/naming.contract.json")).areas.media.forms : name => regex("^[^{]*", form) }
  listing_photo_prefixes      = [for form in ["listing_photo_upload", "listing_photo", "listing_photo_public"] : local.listing_photo_heads[form]]
  listing_photo_marker_prefix = local.listing_photo_heads.listing_photo_public
  listing_photo_purge         = local.listing_api.photo_purge
  # What a photo's key is purged at: the original and each display size, on each photo host, as the front door names
  # them (infra/cdn photos.tf photo_hosts and photo_option_prefixes); a URL is a prefix and the key.
  listing_photo_media = jsondecode(file("${path.module}/../../config/r2-connections.contract.json"))
  listing_photo_hosts = sort(distinct([
    jsondecode(file("${path.module}/../../config/cdn-front-door.contract.json")).doors.catalog.origin_hostname,
    local.listing_photo_media.parcel_by_pnu_gateway.section_packs.preview_worker.public_hostname,
  ]))
  listing_photo_purge_prefixes = flatten([for host in local.listing_photo_hosts : concat(["https://${host}/"], flatten([
    for format in local.listing_photo_media.parcel_media.display.formats : [
      for width in local.listing_photo_media.parcel_media.display.widths :
      "https://${host}/cdn-cgi/image/width=${width},fit=${local.listing_photo_media.parcel_media.display.fit},format=${format.format}/"
      if width <= try(format.max_width, width)
    ]
  ]))])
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

# The tunnel's token and the Access service token the listing API shows the member API's edge, in the one secret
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
# project's id (the audience of a member's token), its Access token to the member API and the photo purge token.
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
    resources = [aws_secretsmanager_secret.foundation_listing.arn, data.aws_secretsmanager_secret.listing_api_edge.arn,
    aws_secretsmanager_secret.identity_results.arn, data.aws_secretsmanager_secret.listing_photo_purge.arn]
  }
  statement {
    sid       = "InjectItsCatalogClient"
    actions   = ["ssm:GetParameters"]
    resources = values(local.listing_api_catalog)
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

# No way in; out, cloudflared's edge port (QUIC on UDP, HTTP/2 on TCP). The tasks' group gives it HTTPS out, the
# catalog's port and the database's.
resource "aws_security_group" "listing_api" {
  name        = local.listing_api.task.security_group
  description = "Listing API task: the tunnel out, nothing in"
  vpc_id      = aws_vpc.platform.id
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
  # DuckDB's scratch for the places it reads (src/lib.rs --copy-dir), at the path the image's user owns (data-api.tf).
  volume {
    name = "copy"
  }
  container_definitions = jsonencode([
    {
      name      = "api"
      image     = var.dagster_image
      essential = true
      command   = ["/opt/foundation-platform/release/foundation-listing-api"]
      # The password reaches sqlx as PGPASSWORD (the URL names none), as the staff task's (staff.tf).
      environment = concat(
        [
          { name = "FOUNDATION_PLATFORM_LISTING_API_LISTEN", value = "127.0.0.1:${local.listing_api_service.api_port}" },
          { name = "FOUNDATION_PLATFORM_LISTING_API_DB_MAX_CONNECTIONS", value = tostring(local.contract.database.connection_budget.clients.listing_api.per_task) },
          { name = "FOUNDATION_PLATFORM_LISTING_API_DATABASE_URL", value = "postgres://${local.foundation.listing_username}@${aws_db_instance.platform.address}:${aws_db_instance.platform.port}/${local.foundation.name}?sslmode=verify-full&application_name=foundation-listing-api" },
          local.database_roots,
          { name = "FOUNDATION_PLATFORM_LISTING_API_COPY_DIR", value = local.data_api_serving },
          { name = "FOUNDATION_PLATFORM_LAKEHOUSE_CATALOG_PROVIDER", value = "iceberg_rest" },
          # Writes: a member's token is verified against the public issuer, and the member API answers who they are and
          # which offices they hold, as the member task verifies (member-api.tf).
          { name = "FOUNDATION_PLATFORM_LISTING_API_OIDC_ISSUER", value = "${local.identity_issuer.scheme}://${local.identity_issuer.host}" },
          { name = "FOUNDATION_PLATFORM_LISTING_API_MEMBER_API_URL", value = "https://${local.member_api.hostname}" },
          # Places: each listing's PNUs asked of the data API's place lookup through the API edge, as the products read it.
          { name = "FOUNDATION_PLATFORM_LISTING_API_DATA_API_URL", value = "https://${local.contract.api_edge.hostname}" },
          # Photo uploads: the vendor's keys through the task's own alias.
          { name = "FOUNDATION_PLATFORM_LISTING_API_PHOTO_VENDOR", value = aws_lambda_function.r2_vend.function_name },
          { name = "FOUNDATION_PLATFORM_LISTING_API_PHOTO_VENDOR_ALIAS", value = aws_lambda_alias.listing_photos.name },
          # Photo purges: the queue, the zone and the URL prefixes of a key.
          { name = "FOUNDATION_PLATFORM_LISTING_API_PHOTO_PURGE_QUEUE", value = aws_sqs_queue.listing_photo_purge.url },
          { name = "FOUNDATION_PLATFORM_LISTING_API_PHOTO_PURGE_ZONE", value = local.contract.ci.cloudflare.zones["perfectory.io"] },
          { name = "FOUNDATION_PLATFORM_LISTING_API_PHOTO_PURGE_PREFIXES", value = jsonencode(local.listing_photo_purge_prefixes) },
        ],
        # One-off (item 12): the old listings' public photos moved to the private form at the start (src/rehome.rs).
        [for mode in compact([try(local.listing_api.rehome_photos, "")]) : { name = "FOUNDATION_PLATFORM_LISTING_API_REHOME_PHOTOS", value = mode }],
      )
      secrets = concat(
        [{ name = "PGPASSWORD", valueFrom = "${aws_secretsmanager_secret.foundation_listing.arn}:password::" }],
        [for name, parameter in local.listing_api_catalog : { name = name, valueFrom = parameter }],
        [
          { name = "FOUNDATION_PLATFORM_LISTING_API_OIDC_AUDIENCE", valueFrom = "${aws_secretsmanager_secret.identity_results.arn}:listing_api_audience::" },
          { name = "FOUNDATION_PLATFORM_LISTING_API_MEMBER_API_ACCESS_CLIENT_ID", valueFrom = "${data.aws_secretsmanager_secret.listing_api_edge.arn}:client_id::" },
          { name = "FOUNDATION_PLATFORM_LISTING_API_MEMBER_API_ACCESS_CLIENT_SECRET", valueFrom = "${data.aws_secretsmanager_secret.listing_api_edge.arn}:client_secret::" },
          { name = "FOUNDATION_PLATFORM_EDGE_CACHE_WRITER_TOKEN", valueFrom = data.aws_secretsmanager_secret.listing_photo_purge.arn },
        ],
      )
      mountPoints = [{ sourceVolume = "copy", containerPath = local.data_api_serving }]
      # The image has Python and no curl: the health route, which reads nothing.
      healthCheck            = merge(local.health_check, { command = ["CMD", "python", "-c", "import urllib.request; urllib.request.urlopen('http://127.0.0.1:${local.listing_api_service.api_port}/healthz', timeout=4)"], startPeriod = 15 })
      readonlyRootFilesystem = true
      logConfiguration       = local.listing_api_logs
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
      healthCheck            = merge(local.health_check, { command = ["CMD", "/usr/local/bin/cloudflared", "tunnel", "--metrics", local.tunnel_metrics, "ready"], startPeriod = 30 })
      readonlyRootFilesystem = true
      logConfiguration       = local.listing_api_logs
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
    security_groups  = [aws_security_group.tasks.id, aws_security_group.listing_api.id]
    assign_public_ip = false
  }
  wait_for_steady_state = true
  # The identity configuration writes the results' <service>_audience its task reads; it runs first.
  depends_on = [aws_iam_role_policy.listing_api_execution, aws_iam_role_policy.listing_api, terraform_data.database_bootstrap, terraform_data.identity_config]
  # Application Auto Scaling owns the count (autoscaling.tf).
  lifecycle {
    ignore_changes = [desired_count]
  }
}
