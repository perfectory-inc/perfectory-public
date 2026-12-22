# The domain-3 member API (contract member_api): one always-on task of two containers, after
# the listing API's shape (listing-api.tf):
#   api          foundation-member-api on the loopback (api_port), from the release's code-location image. It reads the
#                store as its own database role, the only role on the schema member, and verifies a member's token with
#                the public issuer's published keys for the platform project (its audience, identity.secrets.results).
#                A contact's columns are sealed with their member's data key, which one KMS key wraps and member-keys.tf
#                keeps, and a phone found by the HMAC of another (keys).
#   cloudflared  the tunnel infra/identity-edge makes, healthy only while connected.
# Nothing comes in to the task: the tunnel is its one way in. It reads no lakehouse table, so it has no catalog client.

locals {
  member_api         = local.contract.member_api
  member_api_service = local.member_api.service
  browser_origins    = jsondecode(file("${path.module}/../../config/r2-connections.contract.json")).browser_origins.origins
  member_api_logs = {
    logDriver = "awslogs"
    options = {
      awslogs-group         = aws_cloudwatch_log_group.member_api.name
      awslogs-region        = local.contract.region
      awslogs-stream-prefix = local.member_api_service.log_prefix
    }
  }
}

# The tunnel's secret, which infra/identity-edge makes, by its full ARN, as the listing task names its (listing-api.tf).
data "aws_secretsmanager_secret" "member_api_tunnel" {
  name = local.member_api.tunnel_secret
}

# The identity verification agency's client (NICE 통합인증, contract member_api.identity_agency_secret): `{}` until the
# owner's contract gives its client id and secret, and the service then answers verification with 503 (fail-closed).
# Written once as `{}`: the values are put in the secret, never in this repository (NICE's guide forbids a public one).
# Imported, not created: the first apply made it, the revert's apply deleted it, and the reapply's create was refused
# ("already scheduled for deletion") until it was restored by hand outside the state. Its id is its ARN, whose suffix
# AWS chose, so the import reads it by name. Once in the state the import plans nothing.
data "aws_secretsmanager_secret" "member_api_identity_agency_restored" {
  name = local.member_api.identity_agency_secret
}

import {
  to = aws_secretsmanager_secret.member_api_identity_agency
  id = data.aws_secretsmanager_secret.member_api_identity_agency_restored.arn
}

resource "aws_secretsmanager_secret" "member_api_identity_agency" {
  name        = local.member_api.identity_agency_secret
  description = "NICE 통합인증 client of the member API: {\"client_id\", \"client_secret\"}, or {} before the contract."
}

resource "aws_secretsmanager_secret_version" "member_api_identity_agency" {
  secret_id                = aws_secretsmanager_secret.member_api_identity_agency.id
  secret_string_wo         = "{}"
  secret_string_wo_version = 1
}

data "aws_iam_policy_document" "member_api_identity_agency" {
  statement {
    sid       = "OnlyTheMemberApiReads"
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
      values   = ["arn:aws:iam::${local.contract.account.id}:role/${local.member_api.task.execution_role}"]
    }
  }
}

resource "aws_secretsmanager_secret_policy" "member_api_identity_agency" {
  secret_arn          = aws_secretsmanager_secret.member_api_identity_agency.arn
  policy              = data.aws_iam_policy_document.member_api_identity_agency.json
  block_public_policy = true
}

# The member sign-in routes' caller (contract member_api.sign_in_caller_secret): Gongzzang's API sends it as its
# bearer, the member API answers no one else on those routes. Minted here; a new version only needs both tasks to start
# again. Only the two tasks' execution roles read it.
resource "aws_secretsmanager_secret" "member_sign_in_caller" {
  name        = local.member_api.sign_in_caller_secret
  description = "The secret Gongzzang's API sends on the member API's sign-in routes; minted by the stack."
}

ephemeral "aws_secretsmanager_random_password" "member_sign_in_caller" {
  password_length     = 48
  exclude_punctuation = true
}

resource "aws_secretsmanager_secret_version" "member_sign_in_caller" {
  secret_id                = aws_secretsmanager_secret.member_sign_in_caller.id
  secret_string_wo         = ephemeral.aws_secretsmanager_random_password.member_sign_in_caller.random_password
  secret_string_wo_version = 1
}

data "aws_iam_policy_document" "member_sign_in_caller" {
  statement {
    sid       = "OnlyTheTwoTasksRead"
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
      values = [for role in [local.member_api.task.execution_role, local.contract.gongzzang_app.task.execution_role] :
      "arn:aws:iam::${local.contract.account.id}:role/${role}"]
    }
  }
}

resource "aws_secretsmanager_secret_policy" "member_sign_in_caller" {
  secret_arn          = aws_secretsmanager_secret.member_sign_in_caller.arn
  policy              = data.aws_iam_policy_document.member_sign_in_caller.json
  block_public_policy = true
}

resource "aws_cloudwatch_log_group" "member_api" {
  name              = local.member_api.task.log_group
  retention_in_days = local.contract.logs.retention_days
}

# A locked account, or five minutes in which no one looked after them (contract identity.lockout): one count and one
# alarm, and the log line says which and for whom, by id.
resource "aws_cloudwatch_log_metric_filter" "account_locks" {
  count          = local.contract.identity.lockout.enabled ? 1 : 0
  name           = "${local.project}-account-locks"
  log_group_name = aws_cloudwatch_log_group.member_api.name
  pattern        = join(" ", [for line in values(local.contract.identity.lockout.log) : "?\"${line}\""])
  metric_transformation {
    namespace = "${local.project}/identity"
    name      = "AccountLocks"
    value     = "1"
  }
}

resource "aws_cloudwatch_metric_alarm" "account_locks" {
  count               = local.contract.identity.lockout.enabled ? 1 : 0
  alarm_name          = "${local.project}-account-locks"
  alarm_description   = "An account was locked by wrong passwords, or locked accounts were not looked after for 5 minutes: ${aws_cloudwatch_log_group.member_api.name} says which. The person opens it with Reset Password on the login page; for someone who keeps locking one, or a stopped unlock, see contract identity.lockout."
  namespace           = "${local.project}/identity"
  metric_name         = aws_cloudwatch_log_metric_filter.account_locks[0].metric_transformation[0].name
  statistic           = "Sum"
  period              = 300
  evaluation_periods  = 1
  threshold           = 1
  comparison_operator = "GreaterThanOrEqualToThreshold"
  treat_missing_data  = "notBreaching"
}

# Execution: pull, write its log, inject its database password, the tunnel token, the members' project id (the
# audience, member_api_audience of the identity results: a member's token alone) and the member link's token. The api container's own calls to AWS are KMS's
# alone, as the task role (member_api below).
resource "aws_iam_role" "member_api_execution" {
  name                 = local.contract.member_api.task.execution_role
  assume_role_policy   = data.aws_iam_policy_document.ecs_tasks_assume.json
  permissions_boundary = local.workload_boundary
}

resource "aws_iam_role_policy_attachment" "member_api_execution" {
  role       = aws_iam_role.member_api_execution.name
  policy_arn = "arn:aws:iam::aws:policy/service-role/AmazonECSTaskExecutionRolePolicy"
}

data "aws_iam_policy_document" "member_api_execution" {
  statement {
    sid     = "InjectItsSecrets"
    actions = ["secretsmanager:GetSecretValue"]
    resources = [aws_secretsmanager_secret.foundation_member.arn, data.aws_secretsmanager_secret.member_api_tunnel.arn,
    aws_secretsmanager_secret.identity_results.arn, aws_secretsmanager_secret.identity_member_link.arn,
    aws_secretsmanager_secret.source[local.member_api.business_registry_key].arn, aws_secretsmanager_secret.member_api_identity_agency.arn,
    aws_secretsmanager_secret.member_sign_in_caller.arn]
  }
}

resource "aws_iam_role_policy" "member_api_execution" {
  name   = "member-api-execution"
  role   = aws_iam_role.member_api_execution.id
  policy = data.aws_iam_policy_document.member_api_execution.json
}

# The task's own role: it seals and opens a contact's columns and finds a phone by its HMAC (contract
# member_api.keys), each key's use granted by the key's own policy alone, to this role.
resource "aws_iam_role" "member_api" {
  name                 = local.contract.member_api.task.task_role
  assume_role_policy   = data.aws_iam_policy_document.ecs_tasks_assume.json
  permissions_boundary = local.workload_boundary
}

# A leaving is written to the erasure ledger (config/privacy-retention.contract.json ledger), outside every database
# backup: the member task only creates a request there (If-None-Match: a request is never rewritten), reads nothing of
# it back, and cannot write the run's results (results_prefix), which mark a leaving done.
locals {
  erasure_ledger = jsondecode(file("${path.module}/../../config/privacy-retention.contract.json")).ledger
}

data "aws_iam_policy_document" "member_api" {
  statement {
    sid       = "RecordALeaving"
    actions   = ["s3:PutObject"]
    resources = ["${aws_s3_bucket.audit.arn}/${local.erasure_ledger.requests_prefix}*"]
    condition {
      test     = "StringEquals"
      variable = "s3:if-none-match"
      values   = ["*"]
    }
  }
}

resource "aws_iam_role_policy" "member_api" {
  name   = "member-api"
  role   = aws_iam_role.member_api.id
  policy = data.aws_iam_policy_document.member_api.json
}

# A member's registration certificate is read once as it is uploaded (services/foundation-member-api certificate.rs), its
# photo sent in the call; Textract names no resource to hold it to. A direct listing's title deed, several pages, is
# read where it is kept beside the member's key (title_deed.rs): Textract reads it with the task's own s3:GetObject.
data "aws_iam_policy_document" "member_api_certificates" {
  statement {
    sid = "ReadACertificate"
    actions = [
      "textract:DetectDocumentText", "textract:StartDocumentTextDetection", "textract:GetDocumentTextDetection",
    ]
    resources = ["*"]
  }
}

resource "aws_iam_role_policy" "member_api_certificates" {
  name   = "member-api-certificates"
  role   = aws_iam_role.member_api.id
  policy = data.aws_iam_policy_document.member_api_certificates.json
}

locals {
  # What the account's root does with a key: administer it, never use it (as the audit witness key's, audit.tf).
  member_key_administration = ["kms:CancelKeyDeletion", "kms:CreateAlias", "kms:DeleteAlias", "kms:Describe*",
    "kms:DisableKey", "kms:EnableKey", "kms:EnableKeyRotation", "kms:DisableKeyRotation", "kms:Get*", "kms:List*",
    "kms:PutKeyPolicy", "kms:RevokeGrant", "kms:ScheduleKeyDeletion", "kms:TagResource", "kms:UntagResource",
  "kms:UpdateAlias", "kms:UpdateKeyDescription"]
}

data "aws_iam_policy_document" "member_contact_key" {
  statement {
    sid       = "TheAccountAdministersTheKey"
    actions   = local.member_key_administration
    resources = ["*"]
    principals {
      type        = "AWS"
      identifiers = ["arn:aws:iam::${local.contract.account.id}:root"]
    }
  }
  # The member task makes and opens members' data keys with it itself (and S3 keeps them under it, member-keys.tf).
  statement {
    sid       = "TheMemberTaskSealsAndOpens"
    actions   = ["kms:GenerateDataKey", "kms:Decrypt"]
    resources = ["*"]
    principals {
      type        = "AWS"
      identifiers = ["*"]
    }
    condition {
      test     = "ArnEquals"
      variable = "aws:PrincipalArn"
      values   = ["arn:aws:iam::${local.contract.account.id}:role/${local.member_api.task.task_role}"]
    }
  }
  # A restore check's role opens the canary member's data key alone (contract member_api.canary, member-keys.tf).
  dynamic "statement" {
    for_each = local.member_api.canary.check_roles
    content {
      sid       = "TheRestoreCheckOpensTheCanary${statement.key}"
      actions   = ["kms:Decrypt"]
      resources = ["*"]
      principals {
        type        = "AWS"
        identifiers = ["*"]
      }
      condition {
        test     = "ArnEquals"
        variable = "aws:PrincipalArn"
        values   = ["arn:aws:iam::${local.contract.account.id}:role/${statement.value}"]
      }
      condition {
        test     = "StringEquals"
        variable = "kms:EncryptionContext:member_id"
        values   = [local.member_api.canary.member_id]
      }
    }
  }
  # S3 opens the keys bucket's objects with this key for the reader (member-keys.tf: SSE-KMS with a bucket key, whose
  # context is the bucket's ARN, not member_id), so a check role reads the canary's object through S3 alone; its IAM
  # policy (member_canary_read) names that one object.
  dynamic "statement" {
    for_each = local.member_api.canary.check_roles
    content {
      sid       = "S3OpensTheCanarysObjectFor${statement.key}"
      actions   = ["kms:Decrypt"]
      resources = ["*"]
      principals {
        type        = "AWS"
        identifiers = ["*"]
      }
      condition {
        test     = "ArnEquals"
        variable = "aws:PrincipalArn"
        values   = ["arn:aws:iam::${local.contract.account.id}:role/${statement.value}"]
      }
      condition {
        test     = "StringEquals"
        variable = "kms:ViaService"
        values   = ["s3.${local.contract.region}.amazonaws.com"]
      }
      condition {
        test     = "StringEquals"
        variable = "kms:EncryptionContext:aws:s3:arn"
        values   = ["arn:aws:s3:::${local.member_api.contact_keys.bucket}"]
      }
    }
  }
  # The old Gongzzang members' import seals the contacts it writes and opens them to compare (member-import.tf), while the
  # contract's member_import.active holds.
  dynamic "statement" {
    for_each = local.contract.member_import.active ? ["import"] : []
    content {
      sid       = "TheMemberImportSealsAndOpens"
      actions   = ["kms:GenerateDataKey", "kms:Decrypt"]
      resources = ["*"]
      principals {
        type        = "AWS"
        identifiers = ["*"]
      }
      condition {
        test     = "ArnEquals"
        variable = "aws:PrincipalArn"
        values   = ["arn:aws:iam::${local.contract.account.id}:role/${local.contract.member_import.task_role}"]
      }
    }
  }
}

resource "aws_kms_key" "member_contact" {
  description             = "Seals a member contact's name, email and phone in their columns."
  enable_key_rotation     = true
  deletion_window_in_days = 30
  policy                  = data.aws_iam_policy_document.member_contact_key.json
}

resource "aws_kms_alias" "member_contact" {
  name          = local.member_api.keys.contact
  target_key_id = aws_kms_key.member_contact.key_id
}

data "aws_iam_policy_document" "member_lookup_key" {
  statement {
    sid       = "TheAccountAdministersTheKey"
    actions   = local.member_key_administration
    resources = ["*"]
    principals {
      type        = "AWS"
      identifiers = ["arn:aws:iam::${local.contract.account.id}:root"]
    }
  }
  statement {
    sid       = "TheMemberTaskFindsAPhone"
    actions   = ["kms:GenerateMac"]
    resources = ["*"]
    principals {
      type        = "AWS"
      identifiers = ["*"]
    }
    condition {
      test     = "ArnEquals"
      variable = "aws:PrincipalArn"
      values   = ["arn:aws:iam::${local.contract.account.id}:role/${local.member_api.task.task_role}"]
    }
  }
  # A CI is kept as its HMAC under this key too; the import makes its members' (member-import.tf).
  statement {
    sid       = "TheMemberImportKeepsACi"
    actions   = ["kms:GenerateMac"]
    resources = ["*"]
    principals {
      type        = "AWS"
      identifiers = ["*"]
    }
    condition {
      test     = "ArnEquals"
      variable = "aws:PrincipalArn"
      values   = ["arn:aws:iam::${local.contract.account.id}:role/${local.contract.member_import.task_role}"]
    }
  }
}

# An HMAC key: KMS turns no HMAC key's material over, so a phone's lookup value stays the same for as long as the key.
resource "aws_kms_key" "member_lookup" {
  description              = "The keyed hash a member contact's phone is found by."
  key_usage                = "GENERATE_VERIFY_MAC"
  customer_master_key_spec = "HMAC_256"
  deletion_window_in_days  = 30
  policy                   = data.aws_iam_policy_document.member_lookup_key.json
}

resource "aws_kms_alias" "member_lookup" {
  name          = local.member_api.keys.lookup
  target_key_id = aws_kms_key.member_lookup.key_id
}

# No way in; out, cloudflared's edge port (QUIC on UDP, HTTP/2 on TCP). The tasks' group gives it HTTPS out (the
# issuer's keys) and the database's port.
resource "aws_security_group" "member_api" {
  name        = local.member_api.task.security_group
  description = "Member API task: the tunnel out, nothing in"
  vpc_id      = aws_vpc.platform.id
}

resource "aws_vpc_security_group_egress_rule" "member_api_tunnel" {
  for_each          = toset(["tcp", "udp"])
  security_group_id = aws_security_group.member_api.id
  ip_protocol       = each.key
  from_port         = local.tunnel_edge_port
  to_port           = local.tunnel_edge_port
  cidr_ipv4         = "0.0.0.0/0"
}

resource "aws_ecs_task_definition" "member_api" {
  family                   = local.member_api.task.family
  requires_compatibilities = ["FARGATE"]
  network_mode             = "awsvpc"
  cpu                      = local.member_api_service.size.cpu
  memory                   = local.member_api_service.size.memory
  execution_role_arn       = aws_iam_role.member_api_execution.arn
  task_role_arn            = aws_iam_role.member_api.arn
  runtime_platform {
    cpu_architecture        = "ARM64"
    operating_system_family = "LINUX"
  }
  container_definitions = jsonencode([
    {
      name      = "api"
      image     = var.dagster_image
      essential = true
      command   = ["/opt/foundation-platform/release/foundation-member-api"]
      # The password reaches sqlx as PGPASSWORD (the URL names none), as the listing task's (listing-api.tf).
      environment = [
        { name = "FOUNDATION_PLATFORM_MEMBER_API_LISTEN", value = "127.0.0.1:${local.member_api_service.api_port}" },
        { name = "FOUNDATION_PLATFORM_MEMBER_API_DATABASE_URL", value = "postgres://${local.foundation.member_username}@${aws_db_instance.platform.address}:${aws_db_instance.platform.port}/${local.foundation.name}?sslmode=require&application_name=foundation-member-api" },
        { name = "FOUNDATION_PLATFORM_MEMBER_API_OIDC_ISSUER", value = "${local.identity_issuer.scheme}://${local.identity_issuer.host}" },
        { name = "FOUNDATION_PLATFORM_MEMBER_API_CONTACT_KEY", value = aws_kms_alias.member_contact.arn },
        { name = "FOUNDATION_PLATFORM_MEMBER_API_CONTACT_KEYS", value = local.contact_keys_url },
        { name = "FOUNDATION_PLATFORM_MEMBER_API_LOOKUP_KEY", value = aws_kms_alias.member_lookup.arn },
        { name = "FOUNDATION_PLATFORM_MEMBER_API_ERASURE_LEDGER", value = "s3://${aws_s3_bucket.audit.id}/${local.erasure_ledger.requests_prefix}" },
        { name = "FOUNDATION_PLATFORM_MEMBER_API_INQUIRIES", value = "s3://${aws_s3_bucket.inquiries.id}/${local.inquiry.prefix}" },
        # Account linking: Zitadel's API by its private name (identity-internal.tf).
        { name = "FOUNDATION_PLATFORM_MEMBER_API_ZITADEL_URL", value = local.identity_internal_url },
        # A verification's window sends the person back to the Gongzzang web alone: its https origins of the one browser list.
        { name = "FOUNDATION_PLATFORM_MEMBER_API_IDENTITY_RETURN_ORIGINS", value = join(",", [for origin in local.browser_origins : origin if startswith(origin, "https://")]) },
        { name = "AWS_REGION", value = local.contract.region },
      ]
      secrets = [
        { name = "PGPASSWORD", valueFrom = "${aws_secretsmanager_secret.foundation_member.arn}:password::" },
        { name = "FOUNDATION_PLATFORM_MEMBER_API_OIDC_AUDIENCE", valueFrom = "${aws_secretsmanager_secret.identity_results.arn}:member_api_audience::" },
        # The staff project, for the console's staff routes alone: terms drafts and approvals, office placements (contract identity.audiences).
        { name = "FOUNDATION_PLATFORM_MEMBER_API_STAFF_AUDIENCE", valueFrom = "${aws_secretsmanager_secret.identity_results.arn}:project_id::" },
        # A business owner's claim asks the National Tax Service with the data.go.kr key (contract member_api.business_registry_key).
        { name = local.member_api.business_registry_key, valueFrom = aws_secretsmanager_secret.source[local.member_api.business_registry_key].arn },
        { name = "FOUNDATION_PLATFORM_MEMBER_API_ZITADEL_TOKEN", valueFrom = "${aws_secretsmanager_secret.identity_member_link.arn}:token::" },
        { name = "FOUNDATION_PLATFORM_MEMBER_API_ZITADEL_ORGANIZATION", valueFrom = "${aws_secretsmanager_secret.identity_member_link.arn}:organization::" },
        # The members' sign-in pages: the login client's token and the member apps it finishes requests of (sign_in.rs).
        { name = "FOUNDATION_PLATFORM_MEMBER_API_SIGN_IN_TOKEN", valueFrom = "${aws_secretsmanager_secret.identity_member_link.arn}:sign_in_token::" },
        { name = "FOUNDATION_PLATFORM_MEMBER_API_SIGN_IN_CLIENTS", valueFrom = "${aws_secretsmanager_secret.identity_member_link.arn}:sign_in_clients::" },
        { name = "FOUNDATION_PLATFORM_MEMBER_API_SIGN_IN_CALLER", valueFrom = aws_secretsmanager_secret.member_sign_in_caller.arn },
        # The synthetic members' ids and kinds (contract identity.synthetic_members), written by the same configuration.
        { name = "FOUNDATION_PLATFORM_MEMBER_API_SYNTHETIC", valueFrom = "${aws_secretsmanager_secret.identity_member_link.arn}:synthetic::" },
        { name = "FOUNDATION_PLATFORM_MEMBER_API_IDENTITY_AGENCY", valueFrom = aws_secretsmanager_secret.member_api_identity_agency.arn },
      ]
      # The image has Python and no curl: the health route, which reads nothing.
      healthCheck      = merge(local.health_check, { command = ["CMD", "python", "-c", "import urllib.request; urllib.request.urlopen('http://127.0.0.1:${local.member_api_service.api_port}/healthz', timeout=4)"], startPeriod = 15 })
      logConfiguration = local.member_api_logs
    },
    {
      name        = "cloudflared"
      image       = local.identity_images.cloudflared
      essential   = true
      command     = ["tunnel", "--no-autoupdate", "run"]
      environment = local.tunnel_environment
      secrets     = [{ name = "TUNNEL_TOKEN", valueFrom = data.aws_secretsmanager_secret.member_api_tunnel.arn }]
      dependsOn   = [{ containerName = "api", condition = "HEALTHY" }]
      # Healthy only while the tunnel holds a connection to the edge, as the listing task's (listing-api.tf).
      healthCheck      = merge(local.health_check, { command = ["CMD", "/usr/local/bin/cloudflared", "tunnel", "--metrics", local.tunnel_metrics, "ready"], startPeriod = 30 })
      logConfiguration = local.member_api_logs
    },
  ])
}

resource "aws_ecs_service" "member_api" {
  name             = local.member_api_service.name
  cluster          = aws_ecs_cluster.platform.id
  task_definition  = aws_ecs_task_definition.member_api.arn
  desired_count    = local.member_api_service.desired_count
  launch_type      = "FARGATE"
  platform_version = "LATEST"
  propagate_tags   = "SERVICE"
  # One task; a new one may start beside the old, since the store is its only state.
  deployment_minimum_healthy_percent = 100
  deployment_maximum_percent         = 200
  deployment_circuit_breaker {
    enable   = local.deployment_circuit_breaker.enable
    rollback = local.deployment_circuit_breaker.rollback
  }
  # The NAT's zone, as the one-off tasks (network.egress): no traffic crosses zones.
  network_configuration {
    subnets          = local.egress_subnets
    security_groups  = [aws_security_group.tasks.id, aws_security_group.member_api.id]
    assign_public_ip = false
  }
  wait_for_steady_state = true
  # A new configuration's secrets (a renewed member link token) reach the task at its next start, as identity's.
  force_new_deployment = true
  triggers = {
    configuration = local.identity_configuration
  }
  # The identity configuration writes the results' <service>_audience its task reads; it runs first.
  depends_on = [aws_iam_role_policy.member_api_execution, aws_secretsmanager_secret_version.member_api_identity_agency, terraform_data.database_bootstrap, terraform_data.identity_config]
}
