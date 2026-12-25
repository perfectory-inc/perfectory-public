# The account's Cloudflare API tokens as code (contract ci.cloudflare.tokens_reason). Applied only with the SSO profile
# (scripts/deploy/aws-stack.py apply cloudflare-tokens, after ci-root, which makes its state key's alias): it reads the
# token maker from a secret only people read, and its state holds the tokens it makes, so OpenTofu encrypts it with the
# people-only key; no CI role plans it.

locals {
  contract = jsondecode(file("${path.module}/../../config/aws-platform.contract.json"))
  account  = local.contract.account.id
  region   = local.contract.region
  edge     = local.contract.ci.cloudflare
  tokens   = local.edge.tokens
  # The account's people (contract account.people), as the fixed layer names them (infra/aws-ci-root main.tf).
  people = [for tail in local.contract.account.people : "arn:aws:iam::${local.account}:${tail}"]
}

terraform {
  required_version = "1.13.11"
  required_providers {
    cloudflare = {
      source  = "cloudflare/cloudflare"
      version = "5.30.0"
    }
    aws = {
      source  = "hashicorp/aws"
      version = "6.72.0"
    }
  }
  backend "s3" {
    bucket              = local.contract.state.bucket
    key                 = local.contract.ci.cloudflare.tokens.state_key
    region              = local.contract.region
    allowed_account_ids = [local.contract.account.id]
    use_lockfile        = true
    encrypt             = true
  }
  # The state and its plans in ciphertext under the people-only key (infra/aws-ci-root mail-state.tf): enforced, so a
  # plaintext state is never written.
  encryption {
    key_provider "aws_kms" "sso" {
      kms_key_id = local.contract.ci.root.sso_secrets_state_key_alias
      region     = local.contract.region
      key_spec   = "AES_256"
    }
    method "aes_gcm" "sso" {
      keys = key_provider.aws_kms.sso
    }
    state {
      method   = method.aes_gcm.sso
      enforced = true
    }
    plan {
      method   = method.aes_gcm.sso
      enforced = true
    }
  }
}

provider "aws" {
  region              = local.region
  allowed_account_ids = [local.account]
  default_tags {
    tags = local.contract.tags
  }
}

# The token maker, read for this run only: never in the state or the plan.
ephemeral "aws_secretsmanager_secret_version" "maker" {
  secret_id = local.tokens.maker_secret_arn
}

provider "cloudflare" {
  # The secret holds the token as plain text, or as a JSON object of one field.
  api_token = try(one(values(jsondecode(ephemeral.aws_secretsmanager_secret_version.maker.secret_string))), ephemeral.aws_secretsmanager_secret_version.maker.secret_string)
}
