# The lakehouse catalog, self-hosted open-source Lakekeeper (accepted by the owner 2026-11-27): prod,
# the catalog Silver and Gold commit to (step A1). The dev rig is retired; the upgrade canary runs the
# same images and probes in CI's containers (scripts/ci/lakekeeper-canary.py). var.environment names the contract,
# config/lakekeeper-<environment>.contract.json, which holds every name and size (the state key too); the account, the
# region, the tags, the state bucket and the platform's network are config/aws-platform.contract.json's.
#
# What it makes (every name is the contract's name): its own ECS cluster; OpenFGA (authz.tf) and Lakekeeper
# (catalog.tf) on Fargate ARM, each with its own database and login, made by a one-off bootstrap task, and its
# migration as a one-off task (database.tf), on an instance of its own (database.tf); a Cognito user pool whose app clients are the
# machine identities (identity.tf); a private DNS name as the internal endpoint; the reconciler task that makes the
# warehouse, namespaces, declared tables and grants and checks drift (reconciler.tf); the warehouse's R2
# credential slot (warehouse.tf); the alarms (alarms.tf); and the acceptance task (acceptance.tf, probes.tf). It reads
# the platform stack by name and changes nothing of it but the egress rules to the catalog of the platform's tasks and
# checks (catalog.tf).
#
# Applied from the laptop with the SSO profile.

variable "environment" {
  description = "prod: names the contract config/lakekeeper-<environment>.contract.json and so the state key. Give it at init and at plan."
  type        = string
  validation {
    condition     = var.environment == "prod"
    error_message = "prod: the dev rig is retired."
  }
}

variable "code_location_image" {
  description = "The release's AWS code-location image by digest (aws-release-images.py's dagster_image), whose publisher the reconciler runs; null: no reconciler or acceptance task."
  type        = string
  default     = null
  validation {
    condition     = var.code_location_image == null || (startswith(coalesce(var.code_location_image, "-"), "${local.platform.images.repository}@") && can(regex("^sha256:[0-9a-f]{64}$", trimprefix(coalesce(var.code_location_image, "-"), "${local.platform.images.repository}@"))))
    error_message = "The image is the platform contract's release repository (images.repository) by digest: never a tag, never another repository."
  }
}

variable "rebuild_request" {
  description = "aws-apply's run id when it was dispatched: a new value runs the reconciler again. Empty on a release's apply."
  type        = string
  default     = ""
}

locals {
  platform = jsondecode(file("${path.module}/../../config/aws-platform.contract.json"))
  env      = jsondecode(file("${path.module}/../../config/lakekeeper-${var.environment}.contract.json"))
  versions = jsondecode(file("${path.module}/../../../../tools/technology-versions.contract.json"))
  name     = local.env.name
  # The operator: the principal the reconciler runs as; it bootstraps Lakekeeper.
  operator = local.env.identity.operator
  region   = local.platform.region
  account  = local.platform.account.id
  # Every role this stack makes carries the CI identity's boundary (infra/aws-ci).
  workload_boundary = "arn:aws:iam::${local.platform.account.id}:policy${local.platform.ci.path}${local.platform.ci.boundary}"
  # A service container that ends is started again in its task, as the platform stack's (infra/aws restart_policy).
  restart_policy = { enabled = true, restartAttemptPeriod = 300 }
}

terraform {
  required_version = "1.13.11"
  required_providers {
    aws = {
      source  = "hashicorp/aws"
      version = "6.72.0"
    }
  }
  # The platform's state bucket, under a key of its own: this stack's state never mixes with the platform's.
  backend "s3" {
    bucket              = local.platform.state.bucket
    key                 = local.env.state_key
    region              = local.platform.region
    allowed_account_ids = [local.platform.account.id]
    use_lockfile        = true
    encrypt             = true
  }
}

provider "aws" {
  region              = local.region
  allowed_account_ids = [local.account]
  default_tags {
    tags = merge(local.platform.tags, { environment = var.environment }, local.env.tags)
  }
}

# The platform stack's network and database, by the names it gives them (infra/aws).
data "aws_vpc" "platform" {
  tags = { Name = local.project }
}

# Its tasks sit in the platform's private subnets and go out through the platform's NAT instance (infra/aws nat.tf, W128 L3).
data "aws_subnets" "private" {
  filter {
    name   = "vpc-id"
    values = [data.aws_vpc.platform.id]
  }
  tags = { tier = "private" }
}

# The private subnet of the platform's NAT zone, the databases' zone too (aws-platform.contract.json network.egress.nat.zone):
# the one-off tasks run there, as the platform's do (infra/aws main.tf egress_subnets); the services stay in every zone.
data "aws_subnets" "egress" {
  filter {
    name   = "vpc-id"
    values = [data.aws_vpc.platform.id]
  }
  filter {
    name   = "availability-zone"
    values = [local.platform.network.egress.nat.zone]
  }
  tags = { tier = "private" }
}

moved {
  from = aws_ecs_cluster.dev
  to   = aws_ecs_cluster.lakekeeper
}

moved {
  from = aws_cloudwatch_log_group.dev
  to   = aws_cloudwatch_log_group.lakekeeper
}

moved {
  from = aws_service_discovery_private_dns_namespace.dev
  to   = aws_service_discovery_private_dns_namespace.lakekeeper
}

resource "aws_ecs_cluster" "lakekeeper" {
  name = local.name
  setting {
    name  = "containerInsights"
    value = "disabled"
  }
}

resource "aws_cloudwatch_log_group" "lakekeeper" {
  name              = "/${local.name}"
  retention_in_days = local.platform.logs.retention_days
}

# The internal endpoint: catalog.<namespace> and authz.<namespace>, a private hosted zone of the platform's VPC.
resource "aws_service_discovery_private_dns_namespace" "lakekeeper" {
  name = "${local.name}.internal"
  vpc  = data.aws_vpc.platform.id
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
      values   = [local.account]
    }
  }
}

locals {
  subnets        = sort(data.aws_subnets.private.ids)
  egress_subnets = sort(data.aws_subnets.egress.ids)
  # The catalog and authz follow their database (coordinator 2026-12-18): with it Single-AZ, in its zone, the NAT's
  # (platform contract network.egress.runs_zone_reason, W147), so a run's catalog call, the catalog's queries and its
  # R2 reads stay in one zone (12-17: 0.23 USD across zones left); that zone's loss takes the database anyway. Multi-AZ
  # (at launch), every zone.
  service_subnets = local.databases.instance.multi_az ? local.subnets : local.egress_subnets
  # Every container logs to the rig's group under its own prefix.
  logs = { for prefix in ["database-bootstrap", "authz-migrate", "authz", "catalog-migrate", "catalog", "metrics", "reconciler", "probe"] : prefix => {
    logDriver = "awslogs"
    options = {
      awslogs-group         = aws_cloudwatch_log_group.lakekeeper.name
      awslogs-region        = local.region
      awslogs-stream-prefix = prefix
    }
  } }
  # How a one-off task is run and waited for: the platform's own rollout step (infra/aws/pre-deploy.sh), which
  # fails unless every container exited 0 and never prints a log line.
  one_off_script = "${path.module}/../aws/pre-deploy.sh"
}

output "cluster" {
  value = aws_ecs_cluster.lakekeeper.name
}

output "log_group" {
  value = aws_cloudwatch_log_group.lakekeeper.name
}

output "subnets" {
  value = join(",", local.subnets)
}
