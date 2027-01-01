# The domain-3 member API (contract member_api): an always-on service made by ../service, after the listing API's shape
# (listing-api.tf). Its task:
#   api          foundation-member-api on its port, from the release's code-location image: the tunnel's on the loopback
#                and our own services' (internal-apis.tf), each route behind its own door. It reads the
#                store as its own database role, the only role on the schema member, and verifies a member's token with
#                the public issuer's published keys for the platform project (its audience, identity.secrets.results).
#                A contact's columns are sealed with their member's data key, which one KMS key wraps and member-keys.tf
#                keeps, and a phone found by the HMAC of another (keys).
#   cloudflared  the tunnel infra/identity-edge makes, healthy only while connected.
# The public comes in by the load balancer and, until the front asks there, by the tunnel; the services that call it reach
# the port (internal-apis.tf). It reads no lakehouse table, so it has no catalog client.

locals {
  member_api         = local.contract.member_api
  member_api_service = jsondecode(file("${path.module}/../../services/foundation-member-api/service.json"))
  member_api_calls   = jsondecode(file("${path.module}/../../services/foundation-member-api/calls.json"))
  browser_origins    = jsondecode(file("${path.module}/../../config/r2-connections.contract.json")).browser_origins.origins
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
      values   = [module.member_api.execution_role.arn]
    }
  }
}

resource "aws_secretsmanager_secret_policy" "member_api_identity_agency" {
  secret_arn          = aws_secretsmanager_secret.member_api_identity_agency.arn
  policy              = data.aws_iam_policy_document.member_api_identity_agency.json
  block_public_policy = true
}

# shortcut: this secret and the listing API's below are the way in of a caller whose role's token is not taken
# (service-callers.tf); both go once the log has said for a day that no service came by its secret.
# The member sign-in routes' caller (contract member_api.sign_in_caller_secret): Gongzzang's web sends it as its
# bearer, the member API answers no one else on those routes. Minted here; a new version only needs both tasks to start
# again. Only the two tasks' execution roles read it.
resource "aws_secretsmanager_secret" "member_sign_in_caller" {
  name        = local.member_api.sign_in_caller_secret
  description = "The secret Gongzzang's web sends on the member API's sign-in routes; minted by the stack."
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
      values   = [module.member_api.execution_role.arn, module.gongzzang.execution_role.arn]
    }
  }
}

resource "aws_secretsmanager_secret_policy" "member_sign_in_caller" {
  secret_arn          = aws_secretsmanager_secret.member_sign_in_caller.arn
  policy              = data.aws_iam_policy_document.member_sign_in_caller.json
  block_public_policy = true
}

# The listing API's own (listing-api.tf): its bearer on the routes only it asks. A standard parameter costs nothing where a
# secret is 0.40 USD a month; the account's own SSM key encrypts it, and the two tasks' execution roles read it.
ephemeral "aws_secretsmanager_random_password" "member_listing_caller" {
  password_length     = 48
  exclude_punctuation = true
}

resource "aws_ssm_parameter" "member_listing_caller" {
  name             = "/${local.project}/member-listing-caller"
  description      = "The secret the listing API sends on the member API's routes only it asks; minted by the stack."
  type             = "SecureString"
  value_wo         = ephemeral.aws_secretsmanager_random_password.member_listing_caller.random_password
  value_wo_version = 1
}

# A leaving, a return and an erasing are records of the erasure ledger (config/privacy-retention.contract.json ledger),
# outside every database backup. Whoever changes a member (the member task, the import, the erasure run) reads their
# newest record and creates the next (If-None-Match: a record is never rewritten); only the run writes its results
# (results_prefix), which mark a leaving done.
locals {
  erasure_ledger = jsondecode(file("${path.module}/../../config/privacy-retention.contract.json")).ledger
}

data "aws_iam_policy_document" "erasure_ledger" {
  statement {
    sid       = "ListAMembersRecords"
    actions   = ["s3:ListBucket"]
    resources = [data.aws_s3_bucket.audit.arn]
    condition {
      test     = "StringLike"
      variable = "s3:prefix"
      values   = ["${local.erasure_ledger.requests_prefix}*"]
    }
  }
  statement {
    sid       = "ReadARecord"
    actions   = ["s3:GetObject"]
    resources = ["${data.aws_s3_bucket.audit.arn}/${local.erasure_ledger.requests_prefix}*"]
  }
  statement {
    sid       = "CreateARecord"
    actions   = ["s3:PutObject"]
    resources = ["${data.aws_s3_bucket.audit.arn}/${local.erasure_ledger.requests_prefix}*"]
    condition {
      test     = "StringEquals"
      variable = "s3:if-none-match"
      values   = ["*"]
    }
  }
}

# Each page of a member's paper is read as it is painted (services/foundation-member-api papers.rs), its picture sent in
# the call; Textract names no resource to hold it to.
data "aws_iam_policy_document" "member_api_certificates" {
  statement {
    sid       = "ReadAPaper"
    actions   = ["textract:DetectDocumentText"]
    resources = ["*"]
  }
}

resource "aws_iam_role_policy" "member_api_certificates" {
  name   = "member-api-certificates"
  role   = module.member_api.role.id
  policy = data.aws_iam_policy_document.member_api_certificates.json
}

locals {
  # What the account's root does with a key: administer it, never use it (as the audit witness key's, infra/aws-base audit.tf).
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
      values   = ["arn:aws:iam::${local.contract.account.id}:role/${module.member_api.role.name}"]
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
      values   = ["arn:aws:iam::${local.contract.account.id}:role/${module.member_api.role.name}"]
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

# The service: everything one of ours has is its module's (../service), and its folder's service.json says the rest.
module "member_api" {
  source            = "../service"
  name              = "member-api"
  service           = local.member_api_service
  platform          = local.service_platform
  group_description = "Member API task: the tunnel out, nothing in"
  image             = var.dagster_image
  health            = local.health_commands["member-api"]
  database = {
    url      = "postgres://${local.foundation.member_username}@${data.aws_db_instance.platform.address}:${data.aws_db_instance.platform.port}/${local.foundation.name}?sslmode=verify-full&application_name=foundation-member-api"
    password = "${data.aws_secretsmanager_secret.foundation_member.arn}:password::"
  }
  # An address read of a paper, looked for inside the VPC: at the edge a request's log would keep it.
  calls = { for called in local.member_api_calls : called => local.internal_urls[replace(called, "-", "_")] if !strcontains(called, ".") }
  environment = {
    FOUNDATION_PLATFORM_MEMBER_API_OIDC_ISSUER  = "${local.identity_issuer.scheme}://${local.identity_issuer.host}"
    FOUNDATION_PLATFORM_MEMBER_API_CONTACT_KEY  = aws_kms_alias.member_contact.arn
    FOUNDATION_PLATFORM_MEMBER_API_CONTACT_KEYS = local.contact_keys_url
    FOUNDATION_PLATFORM_MEMBER_API_PAPERS       = local.papers_url
    # Each start sends synthetic papers and a claim a member's way, to the tax office's answer (paper_check.rs).
    FOUNDATION_PLATFORM_MEMBER_API_CHECK_PAPERS   = "true"
    FOUNDATION_PLATFORM_MEMBER_API_LOOKUP_KEY     = aws_kms_alias.member_lookup.arn
    FOUNDATION_PLATFORM_MEMBER_API_ERASURE_LEDGER = "s3://${data.aws_s3_bucket.audit.id}/${local.erasure_ledger.requests_prefix}"
    FOUNDATION_PLATFORM_MEMBER_API_INQUIRIES      = "s3://${aws_s3_bucket.inquiries.id}/${local.inquiry.prefix}"
    # Account linking: Zitadel's API by its private name (identity-internal.tf).
    FOUNDATION_PLATFORM_MEMBER_API_ZITADEL_URL = local.identity_internal_url
    # A verification's window sends the person back to the Gongzzang web alone: its https origins of the one browser list.
    FOUNDATION_PLATFORM_MEMBER_API_IDENTITY_RETURN_ORIGINS = join(",", [for origin in local.browser_origins : origin if startswith(origin, "https://")])
    # Our services that call it, each by its task's role, and who signs their tokens (service-callers.tf).
    FOUNDATION_PLATFORM_MEMBER_API_CALLERS        = jsonencode({ for name, role in local.member_callers : name => role.arn })
    FOUNDATION_PLATFORM_MEMBER_API_CALLERS_ISSUER = data.aws_iam_outbound_web_identity_federation.account.issuer_identifier
    AWS_REGION                                    = local.contract.region
  }
  secrets = {
    FOUNDATION_PLATFORM_MEMBER_API_OIDC_AUDIENCE = "${aws_secretsmanager_secret.identity_results.arn}:member_api_audience::"
    # The staff project, for the console's staff routes alone: terms drafts and approvals, office placements (contract identity.audiences).
    FOUNDATION_PLATFORM_MEMBER_API_STAFF_AUDIENCE = "${aws_secretsmanager_secret.identity_results.arn}:project_id::"
    # A business owner's claim asks the National Tax Service with the data.go.kr key (contract member_api.business_registry_key).
    (local.member_api.business_registry_key)            = aws_secretsmanager_secret.source[local.member_api.business_registry_key].arn
    FOUNDATION_PLATFORM_MEMBER_API_ZITADEL_TOKEN        = "${aws_secretsmanager_secret.identity_member_link.arn}:token::"
    FOUNDATION_PLATFORM_MEMBER_API_ZITADEL_ORGANIZATION = "${aws_secretsmanager_secret.identity_member_link.arn}:organization::"
    # The members' sign-in pages: the login client's token and the member apps it finishes requests of (sign_in.rs).
    FOUNDATION_PLATFORM_MEMBER_API_SIGN_IN_TOKEN   = "${aws_secretsmanager_secret.identity_member_link.arn}:sign_in_token::"
    FOUNDATION_PLATFORM_MEMBER_API_SIGN_IN_CLIENTS = "${aws_secretsmanager_secret.identity_member_link.arn}:sign_in_clients::"
    FOUNDATION_PLATFORM_MEMBER_API_SIGN_IN_CALLER  = aws_secretsmanager_secret.member_sign_in_caller.arn
    FOUNDATION_PLATFORM_MEMBER_API_LISTING_CALLER  = aws_ssm_parameter.member_listing_caller.arn
    # The synthetic members' ids and kinds (contract identity.synthetic_members), written by the same configuration.
    FOUNDATION_PLATFORM_MEMBER_API_SYNTHETIC       = "${aws_secretsmanager_secret.identity_member_link.arn}:synthetic::"
    FOUNDATION_PLATFORM_MEMBER_API_IDENTITY_AGENCY = aws_secretsmanager_secret.member_api_identity_agency.arn
  }
  execution_statements = [{
    sid = "InjectTheListingCaller", actions = ["ssm:GetParameters"], resources = [aws_ssm_parameter.member_listing_caller.arn]
  }]
  # What it does to its keys, its papers and the customers' mail beside (member-keys.tf, member-papers.tf, inquiries.tf).
  policy   = { json = data.aws_iam_policy_document.erasure_ledger.json }
  tunnel   = { image = local.identity_images.cloudflared, token = data.aws_secretsmanager_secret.member_api_tunnel.arn }
  door     = module.doors.services["member-api"]
  registry = aws_service_discovery_service.internal["member_api"].arn
  # A new configuration's secrets (a renewed member link token) reach the task at its next start, as identity's.
  restart_on = { configuration = local.identity_configuration }
  # The identity configuration writes the results' <service>_audience its task reads; it runs first.
  after = [aws_secretsmanager_secret_version.member_api_identity_agency.version_id, terraform_data.identity_config.id]
}

# Where each stood before the module; they go in a later deployment.
moved {
  from = aws_cloudwatch_log_group.member_api
  to   = module.member_api.aws_cloudwatch_log_group.this
}

moved {
  from = aws_iam_role.member_api_execution
  to   = module.member_api.aws_iam_role.execution
}

moved {
  from = aws_iam_role_policy_attachment.member_api_execution
  to   = module.member_api.aws_iam_role_policy_attachment.execution
}

moved {
  from = aws_iam_role_policy.member_api_execution
  to   = module.member_api.aws_iam_role_policy.execution
}

moved {
  from = aws_iam_role.member_api
  to   = module.member_api.aws_iam_role.task
}

moved {
  from = aws_iam_role_policy.member_api
  to   = module.member_api.aws_iam_role_policy.task[0]
}

moved {
  from = aws_security_group.member_api
  to   = module.member_api.aws_security_group.this
}

moved {
  from = aws_vpc_security_group_egress_rule.member_api_tunnel
  to   = module.member_api.aws_vpc_security_group_egress_rule.tunnel
}

moved {
  from = aws_ecs_task_definition.member_api
  to   = module.member_api.aws_ecs_task_definition.this
}

moved {
  from = aws_ecs_service.member_api
  to   = module.member_api.aws_ecs_service.this
}
