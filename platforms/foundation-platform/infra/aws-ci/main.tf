# The CI identity of the AWS platform account (root ADR-0627): GitHub's OIDC provider, the plan role a pull
# request's workflow assumes, the apply role main's environment assumes, and the permissions boundary every
# role of the stacks CI applies carries. Every name, the subject's parts and the stacks CI applies are the
# contract's (config/aws-platform.contract.json `ci`).
#
# Applied only from the laptop with the SSO profile (docs/runbooks/aws-platform.md, "CI 의 신원"): CI plans this
# stack and never applies it, and the apply role may not touch what it makes, so no workflow can widen its own
# role or lift the boundary.

locals {
  contract   = jsondecode(file("${path.module}/../../config/aws-platform.contract.json"))
  ci         = local.contract.ci
  account    = local.contract.account.id
  region     = local.contract.region
  repository = jsondecode(file("${path.module}/../../../../tools/github/repository-identity.json"))
  # GitHub's immutable subject: the owner and the repository each with its id (the repository's OIDC subject
  # setting use_immutable_subject; GitHub's answer on 2026-11-29 was this very prefix). A renamed or re-created
  # repository is not this one.
  subject = "repo:${local.repository.owner.login}@${local.repository.owner.id}/${split("/", local.repository.full_name)[1]}@${local.repository.repository_id}"

  # The stacks CI applies, and the directory of each one's state key in the state bucket.
  ci_stacks = { for name, stack in local.ci.stacks : name => stack if stack.applied_by == "ci" }
  lakekeeper = { for name, stack in local.ci_stacks : name => jsondecode(file("${path.module}/../../config/lakekeeper-${stack.environment}.contract.json"))
  if lookup(stack, "environment", null) != null }
  ci_state_keys = [for name, stack in local.ci_stacks : lookup(stack, "environment", null) == null ? local.contract.state.key : local.lakekeeper[name].state_key]

  state_bucket = "arn:aws:s3:::${local.contract.state.bucket}"
  # What the apply role may create and change: roles and managed policies named <name>-... or under /<name>/.
  managed_roles = flatten([for name in local.ci.managed_names : ["arn:aws:iam::${local.account}:role/${name}-*", "arn:aws:iam::${local.account}:role/${name}/*"]])
  # The managed roles RDS is handed for Enhanced Monitoring (<name>...-rds-monitoring), the one PassRole without a
  # service condition (apply.tf HandRdsItsMonitoringRoles).
  rds_monitoring_roles = [for name in local.ci.managed_names : "arn:aws:iam::${local.account}:role/${name}*-rds-monitoring"]
  managed_policies     = flatten([for name in local.ci.managed_names : ["arn:aws:iam::${local.account}:policy/${name}-*", "arn:aws:iam::${local.account}:policy/${name}/*"]])
  # The instance profiles the stacks make for their instances' roles (the NAT instance, infra/aws nat.tf), by the same names.
  # The Auto Scaling groups they make (the NAT instance's), by the same names.
  managed_autoscaling_groups = flatten([for name in local.ci.managed_names : "arn:aws:autoscaling:${local.region}:${local.account}:autoScalingGroup:*:autoScalingGroupName/${name}-*"])
  managed_instance_profiles  = flatten([for name in local.ci.managed_names : ["arn:aws:iam::${local.account}:instance-profile/${name}-*", "arn:aws:iam::${local.account}:instance-profile/${name}/*"]])
  # The SSM parameters and the KMS key aliases the stacks keep, by the same names (/<name>-.../ or /<name>/...).
  managed_parameters = flatten([for name in local.ci.managed_names : ["arn:aws:ssm:${local.region}:${local.account}:parameter/${name}-*", "arn:aws:ssm:${local.region}:${local.account}:parameter/${name}/*"]])
  managed_aliases    = flatten([for name in local.ci.managed_names : ["arn:aws:kms:${local.region}:${local.account}:alias/${name}-*", "arn:aws:kms:${local.region}:${local.account}:alias/${name}/*"]])
  # This stack's own: the roles, their policies, the issuer, and the edge states' key, which carries the project's
  # tag like the keys the apply role keeps (apply.tf KeepTheProjectsKeys) and so is named here.
  ci_identity = [
    "arn:aws:iam::${local.account}:role${local.ci.path}*",
    "arn:aws:iam::${local.account}:policy${local.ci.path}*",
    "arn:aws:iam::${local.account}:oidc-provider/${local.ci.oidc.issuer}",
    aws_kms_key.edge_state.arn,
  ]
}

terraform {
  required_version = "1.13.10"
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

# GitHub's token issuer. AWS checks this issuer's certificate against its own trusted root CAs, so no
# thumbprint is kept (the provider's documentation names GitHub among those issuers).
resource "aws_iam_openid_connect_provider" "github" {
  url            = "https://${local.ci.oidc.issuer}"
  client_id_list = [local.ci.oidc.audience]
}

output "plan_role_arn" {
  value = aws_iam_role.plan.arn
}

output "apply_role_arn" {
  value = aws_iam_role.apply.arn
}

output "workload_boundary_arn" {
  value = aws_iam_policy.workload_boundary.arn
}
