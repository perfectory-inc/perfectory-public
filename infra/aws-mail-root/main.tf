terraform {
  required_version = "1.13.11"
  required_providers {
    aws = {
      source  = "hashicorp/aws"
      version = "6.72.0"
    }
  }
  backend "s3" {
    bucket              = local.contract.state.bucket
    key                 = local.contract.identity.smtp.state_key
    region              = local.contract.region
    allowed_account_ids = [local.contract.account.id]
    use_lockfile        = true
    encrypt             = true
  }
  # The state and its plans in ciphertext under the mail state key (infra/aws-ci-root mail-state.tf): enforced, so a
  # plaintext state is never written.
  encryption {
    key_provider "aws_kms" "mail" {
      kms_key_id = local.contract.identity.smtp.state_key_alias
      region     = local.contract.region
      key_spec   = "AES_256"
    }
    method "aes_gcm" "mail" {
      keys = key_provider.aws_kms.mail
    }
    state {
      method   = method.aes_gcm.mail
      enforced = true
    }
    plan {
      method   = method.aes_gcm.mail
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
