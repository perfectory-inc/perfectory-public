# The CI identity's fixed layer (root ADR-0640; contract ci.root): GitHub's OIDC provider, the IAM pipeline role that
# applies infra/aws-ci (iam.tf), the ceiling every role under ci.path carries and the workload boundary every role of
# the ci stacks carries (boundaries.tf), and the two things that hold data, the edge states' key and the Lakekeeper
# canary's slot (slots.tf).
#
# Applied only from the laptop with the SSO profile (docs/runbooks/aws-platform.md, "CI 의 신원"): no role under
# ci.path may change any of it (the ceiling refuses it, and the IAM pipeline role's own policy refuses it again), so
# what CI can grant itself is fixed here, whatever a merged change of infra/aws-ci says.

locals {
  contract   = jsondecode(file("${path.module}/../../config/aws-platform.contract.json"))
  ci         = local.contract.ci
  account    = local.contract.account.id
  region     = local.contract.region
  repository = jsondecode(file("${path.module}/../../../../tools/github/repository-identity.json"))
  # GitHub's immutable subject: the owner and the repository each with its id (the repository's OIDC subject setting
  # use_immutable_subject; GitHub's answer on 2026-11-29 was this very prefix). A renamed or re-created repository is
  # not this one.
  subject = "repo:${local.repository.owner.login}@${local.repository.owner.id}/${split("/", local.repository.full_name)[1]}@${local.repository.repository_id}"

  state_bucket = "arn:aws:s3:::${local.contract.state.bucket}"
  # This layer's IAM, under its own path: a grant on role/perfectory-ci/* never matches role/perfectory-ci-root/...
  root_roles    = "arn:aws:iam::${local.account}:role${local.ci.root.path}*"
  root_policies = "arn:aws:iam::${local.account}:policy${local.ci.root.path}*"
  # The CI's roles and policies, which infra/aws-ci keeps and the IAM pipeline role applies.
  ci_roles    = "arn:aws:iam::${local.account}:role${local.ci.path}*"
  ci_policies = "arn:aws:iam::${local.account}:policy${local.ci.path}*"
  # The workload boundary keeps the name and path it had in infra/aws-ci: the stacks name it so (infra/aws main.tf,
  # infra/aws-lakekeeper main.tf), and it is held by its full name instead.
  workload_boundary = "arn:aws:iam::${local.account}:policy${local.ci.path}${local.ci.boundary}"
  ceiling           = "arn:aws:iam::${local.account}:policy${local.ci.root.path}${local.ci.ceiling}"
  oidc_provider     = "arn:aws:iam::${local.account}:oidc-provider/${local.ci.oidc.issuer}"
  # The IAM pipeline role by its ARN, as aws:PrincipalArn names a session of it.
  iam_role = "arn:aws:iam::${local.account}:role${local.ci.root.path}${local.ci.iam.role}"
  # The IAM the stacks CI applies may keep, kind by kind under the contract's managed names, in the forms the stacks
  # use: roles <name>-... and under the run path /<name>/, policies and instance profiles <name>-... (infra/aws-ci's
  # apply role is held to the same names). Never a user, a group or an identity provider, whatever its name.
  managed_iam = flatten([for name in local.ci.managed_names : [for form in ["role/${name}-*", "role/${name}/*", "policy/${name}-*", "instance-profile/${name}-*"] : "arn:aws:iam::${local.account}:${form}"]])
  # Every machine role: the CI's, this layer's and the stacks' (the managed names' role forms). infra/aws-mail-root's
  # key and secret refuse them (mail-state.tf; that stack says the same of its secret).
  machine_roles = concat([local.ci_roles, local.root_roles], [for arn in local.managed_iam : arn if strcontains(arn, ":role/")])
  # The roles AWS services make for themselves (iam:CreateServiceLinkedRole).
  service_linked_roles = "arn:aws:iam::${local.account}:role/aws-service-role/*"
}

terraform {
  required_version = "1.13.11"
  required_providers {
    aws = {
      source  = "hashicorp/aws"
      version = "6.72.0"
    }
  }
  # The platform's state bucket, under a key of its own that every CI role may read and none may write (the ceiling).
  backend "s3" {
    bucket              = local.contract.state.bucket
    key                 = local.contract.ci.root.state_key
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

# GitHub's token issuer. AWS checks this issuer's certificate against its own trusted root CAs, so no thumbprint is
# kept (the provider's documentation names GitHub among those issuers). Made by infra/aws-ci until root ADR-0640.
resource "aws_iam_openid_connect_provider" "github" {
  url            = "https://${local.ci.oidc.issuer}"
  client_id_list = [local.ci.oidc.audience]
}

output "iam_role_arn" {
  value = aws_iam_role.iam.arn
}

output "ceiling_arn" {
  value = aws_iam_policy.ceiling.arn
}

output "workload_boundary_arn" {
  value = aws_iam_policy.workload_boundary.arn
}

output "edge_state_key_arn" {
  value = aws_kms_key.edge_state.arn
}
