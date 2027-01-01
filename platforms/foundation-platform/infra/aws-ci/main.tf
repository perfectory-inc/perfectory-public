# What the CI identity of the AWS platform account may do: the policies of the plan role a
# pull request's workflow assumes, the apply role main's environment assumes, the edge and alarm roles and the
# canary's role. Every name and the stacks CI applies are the contract's (config/aws-platform.contract.json `ci`).
#
# The roles themselves are its fixed layer's, infra/aws-ci-root, with GitHub's OIDC provider, the
# ceiling every one of them carries, the workload boundary, the IAM pipeline role, the edge states' key and the
# canary's slot. No role may change any of that, so whatever this stack's policies say, a CI role holds at most the
# ceiling, and only this repository's subjects may assume one.

locals {
  contract = jsondecode(file("${path.module}/../../config/aws-platform.contract.json"))
  ci       = local.contract.ci
  account  = local.contract.account.id
  region   = local.contract.region

  # The stacks CI applies, and the directory of each one's state key in the state bucket.
  ci_stacks = { for name, stack in local.ci.stacks : name => stack if stack.applied_by == "ci" }
  lakekeeper = { for name, stack in local.ci_stacks : name => jsondecode(file("${path.module}/../../config/lakekeeper-${stack.environment}.contract.json"))
  if lookup(stack, "environment", null) != null }
  ci_state_keys = [for name, stack in local.ci_stacks : lookup(stack, "environment", null) == null ? lookup(stack, "state_key", local.contract.state.key) : local.lakekeeper[name].state_key]

  state_bucket = "arn:aws:s3:::${local.contract.state.bucket}"
  # What the apply role may create and change: roles and managed policies named <name>-... or under /<name>/.
  managed_roles = flatten([for name in local.ci.managed_names : ["arn:aws:iam::${local.account}:role/${name}-*", "arn:aws:iam::${local.account}:role/${name}/*"]])
  # The managed roles RDS is handed for Enhanced Monitoring (<name>...-rds-monitoring), the one PassRole without a
  # service condition (apply.tf HandRdsItsMonitoringRoles).
  rds_monitoring_roles = [for name in local.ci.managed_names : "arn:aws:iam::${local.account}:role/${name}*-rds-monitoring"]
  managed_policies     = flatten([for name in local.ci.managed_names : ["arn:aws:iam::${local.account}:policy/${name}-*", "arn:aws:iam::${local.account}:policy/${name}/*"]])
  # The instance profiles the stacks make for their instances' roles (the NAT instance, infra/aws-base nat.tf), by the same names.
  # The Auto Scaling groups they make (the NAT instance's), by the same names.
  managed_autoscaling_groups = flatten([for name in local.ci.managed_names : "arn:aws:autoscaling:${local.region}:${local.account}:autoScalingGroup:*:autoScalingGroupName/${name}-*"])
  managed_instance_profiles  = flatten([for name in local.ci.managed_names : ["arn:aws:iam::${local.account}:instance-profile/${name}-*", "arn:aws:iam::${local.account}:instance-profile/${name}/*"]])
  # The SSM parameters and the KMS key aliases the stacks keep, by the same names (/<name>-.../ or /<name>/...).
  managed_parameters = flatten([for name in local.ci.managed_names : ["arn:aws:ssm:${local.region}:${local.account}:parameter/${name}-*", "arn:aws:ssm:${local.region}:${local.account}:parameter/${name}/*"]])
  managed_aliases    = flatten([for name in local.ci.managed_names : ["arn:aws:kms:${local.region}:${local.account}:alias/${name}-*", "arn:aws:kms:${local.region}:${local.account}:alias/${name}/*"]])
  # The audit chain's bucket (infra/aws-base audit.tf).
  audit_bucket = "arn:aws:s3:::${local.contract.audit.bucket}"
  # The load test's files (infra/aws check.tf).
  load_results_bucket = "arn:aws:s3:::${local.contract.checks.load.results.bucket}"
  # The work store (infra/aws work.tf, contract collect.work_store): the runs' handoffs.
  work_bucket = "arn:aws:s3:::${local.contract.collect.work_store.bucket}"
  # The customers' listing photos' copy (infra/aws customer-photos.tf, contract customer_photos).
  customer_photo_copy = "arn:aws:s3:::${local.contract.customer_photos.copy_bucket}"
  # The members' data keys (infra/aws member-keys.tf, contract member_api.contact_keys).
  member_keys_bucket = "arn:aws:s3:::${local.contract.member_api.contact_keys.bucket}"
  # The members' papers (infra/aws member-papers.tf, contract member_api.papers).
  member_papers_bucket = "arn:aws:s3:::${local.contract.member_api.papers.bucket}"
  # The customers' mail (infra/aws inquiries.tf, contract member_api.inquiry).
  inquiry_bucket = "arn:aws:s3:::${local.contract.member_api.inquiry.bucket}"
  # The web's static files of the releases a window may still have open (infra/aws-ci-root kept-static.tf).
  kept_static = "arn:aws:s3:::${local.contract.gongzzang_app.kept_static.bucket}/${local.contract.gongzzang_app.kept_static.prefix}*"
  # Which release moved production and when (infra/aws-ci-root said.tf, contract says).
  moves = "arn:aws:s3:::${local.contract.says.bucket}/${local.contract.says.moves_prefix}*"
  # The workload boundary, the fixed layer's (infra/aws-ci-root), by the name it keeps.
  workload_boundary = "arn:aws:iam::${local.account}:policy${local.ci.path}${local.ci.boundary}"
}

# The edge states' key is the fixed layer's (infra/aws-ci-root slots.tf); the Cloudflare role uses it by its alias.
data "aws_kms_alias" "edge_state" {
  name = local.ci.cloudflare.state_key_alias
}

terraform {
  required_version = "1.13.13"
  required_providers {
    aws = {
      source  = "hashicorp/aws"
      version = "6.72.0"
    }
  }
  # The platform's state bucket, under a key of its own that the apply role may read but never write.
  backend "s3" {
    bucket              = local.contract.state.bucket
    key                 = local.contract.ci.state_key
    region              = local.contract.region
    allowed_account_ids = [local.contract.account.id]
    use_lockfile        = true
    encrypt             = true
  }
}

provider "aws" {
  region              = local.region
  allowed_account_ids = [local.account]
  default_tags {
    tags = local.contract.tags
  }
}

# The commit whose files this stack was applied from (scripts/deploy/aws-stack.py source_commit: the newest change to
# them up to main's HEAD). Its state keeps it, so no run applies older files over newer ones (W133, 2026-12-09: an
# aws-apply run applied its release's infra/aws-ci over the coordinator's newer apply and every plan failed), and a
# rollback returns to it.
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
