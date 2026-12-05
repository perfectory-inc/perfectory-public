# The CI identity of the AWS platform account (root ADR-0627): the plan role a pull request's workflow assumes, the
# apply role main's environment assumes, the edge and alarm roles and the canary's role, and their policies. Every
# name, the subject's parts and the stacks CI applies are the contract's (config/aws-platform.contract.json `ci`).
#
# Its fixed layer is infra/aws-ci-root (root ADR-0640): GitHub's OIDC provider, the ceiling every role here carries,
# the workload boundary, the IAM pipeline role, the edge states' key and the canary's slot. No role here may change
# any of that, so whatever this stack's policies say, a role here holds at most the ceiling.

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
  # The fixed layer's (infra/aws-ci-root), by the names it makes them under.
  oidc_provider     = "arn:aws:iam::${local.account}:oidc-provider/${local.ci.oidc.issuer}"
  ceiling           = "arn:aws:iam::${local.account}:policy${local.ci.root.path}${local.ci.ceiling}"
  workload_boundary = "arn:aws:iam::${local.account}:policy${local.ci.path}${local.ci.boundary}"
  # The CI identity, both layers: the roles, their policies, the issuer, and the edge states' key, which carries the
  # project's tag like the keys the apply role keeps (apply.tf KeepTheProjectsKeys) and so is named here.
  ci_identity = [
    "arn:aws:iam::${local.account}:role${local.ci.path}*",
    "arn:aws:iam::${local.account}:policy${local.ci.path}*",
    "arn:aws:iam::${local.account}:role${local.ci.root.path}*",
    "arn:aws:iam::${local.account}:policy${local.ci.root.path}*",
    local.oidc_provider,
    data.aws_kms_alias.edge_state.target_key_arn,
  ]
}

# The edge states' key is the fixed layer's (infra/aws-ci-root slots.tf); the Cloudflare role uses it by its alias.
data "aws_kms_alias" "edge_state" {
  name = local.ci.cloudflare.state_key_alias
}

# What infra/aws-ci-root adopts (root ADR-0640): this stack lets each go from its state and keeps the object, which the
# fixed layer's import takes as it is. The SSO profile applies infra/aws-ci-root first, then this stack.
removed {
  from = aws_iam_openid_connect_provider.github
  lifecycle {
    destroy = false
  }
}

removed {
  from = aws_iam_policy.workload_boundary
  lifecycle {
    destroy = false
  }
}

removed {
  from = aws_kms_key.edge_state
  lifecycle {
    destroy = false
  }
}

removed {
  from = aws_kms_alias.edge_state
  lifecycle {
    destroy = false
  }
}

removed {
  from = aws_secretsmanager_secret.canary_r2
  lifecycle {
    destroy = false
  }
}

removed {
  from = aws_secretsmanager_secret_policy.canary_r2
  lifecycle {
    destroy = false
  }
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

output "plan_role_arn" {
  value = aws_iam_role.plan.arn
}

output "apply_role_arn" {
  value = aws_iam_role.apply.arn
}
