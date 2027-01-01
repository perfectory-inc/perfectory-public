# What this stack asks AWS for: the real provider plans it with made-up credentials and no call, so a policy is read as
# AWS would be sent it, whatever names and locals wrote it.
provider "aws" {
  region                      = "ap-northeast-2"
  access_key                  = "test"
  secret_key                  = "test"
  skip_credentials_validation = true
  skip_requesting_account_id  = true
  skip_metadata_api_check     = true
}

run "the_mail_stack" {
  command = plan

  assert {
    condition = jsondecode(aws_iam_user_policy.smtp.policy).Statement == [{
      Sid       = "SendAsTheSenderOnly"
      Effect    = "Allow"
      Action    = "ses:SendRawEmail"
      Resource  = "arn:aws:ses:${local.region}:${local.account}:identity/${local.contract.identity.smtp.domain}"
      Condition = { StringEquals = { "ses:FromAddress" = local.contract.identity.smtp.sender_address } }
    }]
    error_message = "The SMTP user may do more than send as the contract's sender from its domain."
  }

  assert {
    condition = jsondecode(aws_secretsmanager_secret_policy.smtp.policy).Statement == [{
      Sid       = "OnlyTheIdentityConfigReads"
      Effect    = "Deny"
      Principal = "*"
      Action    = "secretsmanager:GetSecretValue"
      Resource  = "*"
      Condition = { ArnNotLike = { "aws:PrincipalArn" = concat(
        ["arn:aws:iam::${local.account}:role/perfectory-platform-identity-config-execution"],
        [for tail in local.contract.account.people : "arn:aws:iam::${local.account}:${tail}"],
      ) } }
    }]
    error_message = "Someone besides the identity config task and the account's people may read the SMTP password."
  }

  assert {
    condition     = aws_secretsmanager_secret_policy.smtp.block_public_policy
    error_message = "The secret's policy could open it to the public."
  }

  assert {
    condition     = aws_secretsmanager_secret_version.smtp.secret_string == null
    error_message = "The SMTP password is written where the state shows it: use secret_string_wo."
  }
}
