# What the platform account's other stacks stand on: the account's budgets, the state bucket, the network, the platform's
# database with the one-off tasks that make and migrate it, the backups, the audit trail's store, and the alarm channel.
# Applied first (contract ci.stacks.base); infra/aws and infra/aws-lakekeeper find what is here by its name, and nothing
# here names what they make. The account, the names, the sizes and where the images come from are
# config/aws-platform.contract.json's. The provider refuses every account but the contract's, so an apply under the wrong
# profile stops before it reads or changes anything.

locals {
  contract = jsondecode(file("${path.module}/../../config/aws-platform.contract.json"))
  # Every role this stack makes carries the CI identity's boundary (infra/aws-ci): the apply role
  # may make and change a role only with it on.
  workload_boundary = "arn:aws:iam::${local.contract.account.id}:policy${local.contract.ci.path}${local.contract.ci.boundary}"
  project           = local.contract.tags.project
  database          = local.contract.database
  # Image pins are the repository's one contract (the one-off tasks' postgres client comes from there).
  versions = jsondecode(file("${path.module}/../../../../tools/technology-versions.contract.json"))
}

terraform {
  required_version = "1.13.13"
  required_providers {
    aws = {
      source  = "hashicorp/aws"
      version = "6.72.0"
    }
    # The NAT instance module's user data (nat.tf: fck-nat's data.cloudinit_config), pinned here as every provider is.
    cloudinit = {
      source  = "hashicorp/cloudinit"
      version = "2.4.1"
    }
  }
  # In the account itself, in the bucket this stack makes. OpenTofu resolves locals in the backend at init.
  backend "s3" {
    bucket              = local.contract.state.bucket
    key                 = local.contract.ci.stacks.base.state_key
    region              = local.contract.region
    allowed_account_ids = [local.contract.account.id]
    use_lockfile        = true
    encrypt             = true
  }
}

variable "budget_alert_emails" {
  description = "The account's own registered address the budget mails. Given at apply time (TF_VAR_budget_alert_emails), never committed: this repository is public."
  type        = list(string)
  sensitive   = true
  validation {
    condition     = length(var.budget_alert_emails) > 0 && length(var.budget_alert_emails) <= 10
    error_message = "A budget that mails nobody is no alarm, and AWS Budgets takes at most 10 addresses."
  }
}

variable "vpc_cidr" {
  description = "The VPC's address block, given at apply time (TF_VAR_vpc_cidr) because this public repository holds no private addressing. Once the VPC exists the runbook reads it back from AWS."
  type        = string
  validation {
    condition     = can(cidrhost(var.vpc_cidr, 0)) && endswith(var.vpc_cidr, "/${local.contract.network.vpc_prefix_length}")
    error_message = "The VPC block is a CIDR of the contract's prefix length."
  }
}

# The release this stack was applied from (scripts/deploy/aws-stack.py variables). Its state keeps it, so no run applies an
# older release over a newer one (2026-12-21: a rerun of an old aws-apply run applied its release, and identity went back
# to a five-connection pool); a newer or the same release applies.
variable "source_commit" {
  type = string
  validation {
    condition     = can(regex("^[0-9a-f]{40}$", var.source_commit))
    error_message = "source_commit is a 40-hex commit."
  }
}

output "source_commit" {
  value = var.source_commit
}

provider "aws" {
  region              = local.contract.region
  allowed_account_ids = [local.contract.account.id]
  default_tags {
    tags = merge(local.contract.tags, { (local.contract.ci.deployers.tag) = "base" })
  }
}

# What another stack's deploy role or tasks change or read as well, so without the base's mark (infra/aws-ci-root
# deployers.tf closes a marked resource to them): a secret that a service of another stack reads too, the audit runs' key,
# and the groups other stacks give rules to. The state bucket too: its settings, its tags among them, are the SSO profile's.
# And the NAT, whose template carries the provider's tags, so a mark would replace the instance; no other deploy role holds
# the calls that change it (infra/aws-ci roles.tf).
provider "aws" {
  alias               = "shared"
  region              = local.contract.region
  allowed_account_ids = [local.contract.account.id]
  default_tags {
    tags = local.contract.tags
  }
}

# The first resource: the account's spend is watched before anything that costs exists. Each notice also goes to the
# alarm topic, which reaches Slack (chatbot.tf); budgets.amazonaws.com may publish to it (alarms.service_publishers).
resource "aws_budgets_budget" "monthly" {
  name         = local.contract.budget.name
  budget_type  = "COST"
  limit_amount = local.contract.budget.limit_usd
  limit_unit   = "USD"
  time_unit    = "MONTHLY"

  dynamic "notification" {
    for_each = local.contract.budget.notifications
    content {
      comparison_operator        = "GREATER_THAN"
      notification_type          = notification.value.type
      threshold                  = tonumber(notification.value.over_usd)
      threshold_type             = "ABSOLUTE_VALUE"
      subscriber_email_addresses = var.budget_alert_emails
      subscriber_sns_topic_arns  = [aws_sns_topic.alarms.arn]
    }
  }

  # Budgets checks it may publish when it saves the notification.
  depends_on = [aws_sns_topic_policy.alarms]
}

# The production checks' runner's own alarm (owner 2026-12-15, W136; contract ci.check.runner.budget): the runner is
# the fixed layer's (infra/aws-ci-root check-runner.tf), its spend is CodeBuild's, the account's only project, and it
# mails the same address as the account's budget.
resource "aws_budgets_budget" "check_runner" {
  name         = local.contract.ci.check.runner.budget.name
  budget_type  = "COST"
  limit_amount = local.contract.ci.check.runner.budget.limit_usd
  limit_unit   = "USD"
  time_unit    = "MONTHLY"

  cost_filter {
    name   = "Service"
    values = [local.contract.ci.check.runner.budget.service]
  }

  dynamic "notification" {
    for_each = local.contract.ci.check.runner.budget.notifications
    content {
      comparison_operator        = "GREATER_THAN"
      notification_type          = notification.value.type
      threshold                  = tonumber(notification.value.over_usd)
      threshold_type             = "ABSOLUTE_VALUE"
      subscriber_email_addresses = var.budget_alert_emails
    }
  }
}

resource "aws_s3_bucket" "state" {
  provider = aws.shared
  bucket   = local.contract.state.bucket
  lifecycle {
    prevent_destroy = true
  }
}

resource "aws_s3_bucket_ownership_controls" "state" {
  bucket = aws_s3_bucket.state.id
  rule {
    object_ownership = "BucketOwnerEnforced"
  }
}

resource "aws_s3_bucket_public_access_block" "state" {
  bucket                  = aws_s3_bucket.state.id
  block_public_acls       = true
  block_public_policy     = true
  ignore_public_acls      = true
  restrict_public_buckets = true
}

resource "aws_s3_bucket_versioning" "state" {
  bucket = aws_s3_bucket.state.id
  versioning_configuration {
    status = "Enabled"
  }
}

resource "aws_s3_bucket_server_side_encryption_configuration" "state" {
  bucket = aws_s3_bucket.state.id
  rule {
    apply_server_side_encryption_by_default {
      sse_algorithm = "AES256"
    }
  }
}

resource "aws_s3_bucket_lifecycle_configuration" "state" {
  bucket = aws_s3_bucket.state.id
  rule {
    id     = "earlier-states-leave"
    status = "Enabled"
    filter {}
    noncurrent_version_expiration {
      noncurrent_days = local.contract.state.noncurrent_days
    }
    abort_incomplete_multipart_upload {
      days_after_initiation = 7
    }
  }
  depends_on = [aws_s3_bucket_versioning.state]
}

data "aws_iam_policy_document" "state" {
  statement {
    sid       = "TlsOnly"
    effect    = "Deny"
    actions   = ["s3:*"]
    resources = [aws_s3_bucket.state.arn, "${aws_s3_bucket.state.arn}/*"]
    principals {
      type        = "*"
      identifiers = ["*"]
    }
    condition {
      test     = "Bool"
      variable = "aws:SecureTransport"
      values   = ["false"]
    }
  }
}

resource "aws_s3_bucket_policy" "state" {
  bucket     = aws_s3_bucket.state.id
  policy     = data.aws_iam_policy_document.state.json
  depends_on = [aws_s3_bucket_public_access_block.state]
}

# The network: no NAT gateway, no load balancer. The tasks and the databases sit in the private subnets, which nothing
# outside reaches and which go out over IPv4 through the NAT instance (nat.tf) and over IPv6 directly (ipv6.tf).
resource "aws_vpc" "platform" {
  cidr_block           = var.vpc_cidr
  enable_dns_support   = true
  enable_dns_hostnames = true
  # A block of Amazon's, a /56: one /64 for each private subnet.
  assign_generated_ipv6_cidr_block = true
  tags = {
    Name = local.project
  }
  # A block other than the live one would replace the network; the plan stops here instead.
  lifecycle {
    prevent_destroy = true
  }
}

# The VPC's default security group keeps no rule, so nothing that forgets to name its own group can talk.
resource "aws_default_security_group" "platform" {
  vpc_id = aws_vpc.platform.id
  tags = {
    Name = "${local.project}-default-closed"
  }
}

resource "aws_internet_gateway" "platform" {
  vpc_id = aws_vpc.platform.id
  tags = {
    Name = local.project
  }
}

resource "aws_subnet" "public" {
  for_each          = local.contract.network.public_subnets
  vpc_id            = aws_vpc.platform.id
  availability_zone = each.key
  cidr_block        = cidrsubnet(var.vpc_cidr, local.contract.network.subnet_newbits, each.value)
  # A task asks for its address (assignPublicIp); nothing gets one by landing here.
  map_public_ip_on_launch = false
  lifecycle {
    prevent_destroy = true
  }
  tags = {
    Name = "${local.project}-public-${each.key}"
    tier = "public"
  }
}

resource "aws_subnet" "private" {
  for_each          = local.contract.network.private_subnets
  vpc_id            = aws_vpc.platform.id
  availability_zone = each.key
  cidr_block        = cidrsubnet(var.vpc_cidr, local.contract.network.subnet_newbits, each.value)
  # Every interface made here gets an IPv6 address, once its way out stands: the route and the groups' rules (ipv6.tf).
  ipv6_cidr_block                 = cidrsubnet(aws_vpc.platform.ipv6_cidr_block, 8, each.value)
  assign_ipv6_address_on_creation = true
  depends_on                      = [aws_route.private_ipv6]
  lifecycle {
    prevent_destroy = true
  }
  tags = {
    Name = "${local.project}-private-${each.key}"
    tier = "private"
  }
}

resource "aws_route_table" "public" {
  vpc_id = aws_vpc.platform.id
  route {
    cidr_block = "0.0.0.0/0"
    gateway_id = aws_internet_gateway.platform.id
  }
  tags = {
    Name = "${local.project}-public"
  }
}

resource "aws_route_table_association" "public" {
  for_each       = aws_subnet.public
  subnet_id      = each.value.id
  route_table_id = aws_route_table.public.id
}

# The private subnets: the VPC's local route, and out through the NAT instance (nat.tf, its module adds the route).
resource "aws_route_table" "private" {
  vpc_id = aws_vpc.platform.id
  tags = {
    Name = "${local.project}-private"
  }
}

resource "aws_route_table_association" "private" {
  for_each       = aws_subnet.private
  subnet_id      = each.value.id
  route_table_id = aws_route_table.private.id
}

# S3 from the private subnets without the NAT (gateway endpoints cost nothing, AWS PrivateLink pricing): the work store,
# and any other S3 call a task makes in the Region.
resource "aws_vpc_endpoint" "s3" {
  vpc_id            = aws_vpc.platform.id
  service_name      = "com.amazonaws.${local.contract.region}.s3"
  vpc_endpoint_type = "Gateway"
  route_table_ids   = [aws_route_table.private.id]
  tags = {
    Name = "${local.project}-s3"
  }
}

# The database's one-off tasks run in the NAT's zone, which is the databases' too (contract network.egress.runs_zone_reason).
locals {
  egress_subnets = [aws_subnet.private[local.contract.network.egress.nat.zone].id]
}

# The names the services and the runs find each other by.
resource "aws_service_discovery_private_dns_namespace" "platform" {
  name = local.contract.dagster.namespace
  vpc  = aws_vpc.platform.id
}

# The cluster and the log group of this stack's own tasks: another stack's deploy role reaches neither.
resource "aws_ecs_cluster" "base" {
  name = local.contract.base.cluster
  setting {
    name  = "containerInsights"
    value = "disabled"
  }
}

resource "aws_cloudwatch_log_group" "base" {
  name              = local.contract.base.log_group
  retention_in_days = local.contract.logs.retention_days
}

data "aws_iam_policy_document" "ecs_tasks_assume" {
  statement {
    actions = ["sts:AssumeRole"]
    principals {
      type        = "Service"
      identifiers = ["ecs-tasks.amazonaws.com"]
    }
    condition {
      test     = "StringEquals"
      variable = "aws:SourceAccount"
      values   = [local.contract.account.id]
    }
  }
}
