# The base of the AWS platform account, where the data jobs move: the
# account's monthly budget, the state bucket this stack keeps its state in, and the network the tasks
# and the database will sit in; Dagster's place is dagster.tf. The account, the names,
# the sizes and where the images come from are config/aws-platform.contract.json's; the stack also reads
# the version contract and the host's own SQL files, and keeps mechanical constants (ports, timings) in
# its .tf files. The provider refuses every account but the contract's, so an apply under the wrong
# profile stops before it reads or changes anything.
# Applied from the laptop with the SSO profile after the PR merges;
# no host applies it.

locals {
  contract = jsondecode(file("${path.module}/../../config/aws-platform.contract.json"))
  # Every role this stack makes carries the CI identity's boundary (infra/aws-ci): the apply role
  # may make and change a role only with it on.
  workload_boundary = "arn:aws:iam::${local.contract.account.id}:policy${local.contract.ci.path}${local.contract.ci.boundary}"
  # Every service container's health-check rhythm; each container adds its own command and startPeriod.
  health_check = { interval = 15, timeout = 5, retries = 4 }
  # Every service's deploy, here alone: a deployment whose new tasks never turn healthy stops and goes back to the
  # last one that did (ECS deployment circuit breaker), so no service is ever left with no healthy task by a deploy.
  deployment_circuit_breaker = { enable = true, rollback = true }
  # cloudflared: the port its tunnels dial Cloudflare's edge on, and the loopback metrics listener its health check asks.
  tunnel_edge_port = 7844
  tunnel_metrics   = "127.0.0.1:20241"
  # On SIGTERM cloudflared takes no new request and waits this long for those in flight: its default, 30 s, is ECS's
  # stopTimeout, whose SIGKILL would cut the last of them. ECS stops a task's containers in reverse of dependsOn, so
  # the tunnel drains while what it serves still runs.
  tunnel_environment = [
    { name = "TUNNEL_METRICS", value = local.tunnel_metrics },
    { name = "TUNNEL_GRACE_PERIOD", value = "25s" },
  ]
}

terraform {
  required_version = "1.13.11"
  required_providers {
    aws = {
      source  = "hashicorp/aws"
      version = "6.72.0"
    }
    # The credential vendor's package (collect.tf).
    archive = {
      source  = "hashicorp/archive"
      version = "2.8.1"
    }
    # The NAT instance module's user data (nat.tf: fck-nat's data.cloudinit_config), pinned here as every provider is.
    cloudinit = {
      source  = "hashicorp/cloudinit"
      version = "2.4.1"
    }
  }
  # In the account itself, made by this stack (the runbook's first apply runs on a local state and
  # moves it here). OpenTofu resolves locals in the backend at init.
  backend "s3" {
    bucket              = local.contract.state.bucket
    key                 = local.contract.state.key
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
  bucket = local.contract.state.bucket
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
  depends_on                      = [aws_route.private_ipv6, aws_vpc_security_group_egress_rule.https_ipv6, aws_vpc_security_group_egress_rule.tunnel_ipv6]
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

# Names and ids only, no secret: the runbook's checks read them.
output "vpc_id" {
  value = aws_vpc.platform.id
}

output "public_subnet_ids" {
  value = { for zone, subnet in aws_subnet.public : zone => subnet.id }
}

# The private subnet of the NAT's zone, which is the databases' zone too (contract network.egress.nat.zone): every task
# that is not a service runs here (the daemon, so every run and the tasks a run starts; the checks; the rollout's one-off
# tasks), so what it reads from R2 and the registries leaves through the NAT, and what it asks the databases, without
# crossing a zone (contract network.egress.runs_zone_reason). So does every service of one copy (2026-12-19 cost plan):
# what it asks the databases and the other services crosses no zone either; identity takes two zones from two copies.
locals {
  egress_subnets = [aws_subnet.private[local.contract.network.egress.nat.zone].id]
}

output "private_subnet_ids" {
  value = { for zone, subnet in aws_subnet.private : zone => subnet.id }
}

resource "aws_service_discovery_private_dns_namespace" "platform" {
  name = local.dagster.namespace
  vpc  = aws_vpc.platform.id
}
