# The mail stack's state key (contract identity.smtp, W130c): infra/aws-mail-root's state holds the SES SMTP user's key
# and SMTP password, and every CI role may read the state bucket's objects, so OpenTofu encrypts that state with this
# key (aws_kms key provider). The account's root keeps the key's administration (AWS's default key policy statement,
# which also keeps the key from becoming unmanageable); its data operations are refused to every principal but the
# account's people (contract account.people: the root user, the admin profile's OrganizationAccountAccessRole, the SSO
# roles), fail closed, so no CI or workload role decrypts the state whatever its own policy grants.
data "aws_iam_policy_document" "mail_state_key" {
  statement {
    sid       = "TheAccountsIamUsesTheKey"
    actions   = ["kms:*"]
    resources = ["*"]
    principals {
      type        = "AWS"
      identifiers = ["arn:aws:iam::${local.account}:root"]
    }
  }
  statement {
    sid       = "OnlyPeopleUseTheKey"
    effect    = "Deny"
    actions   = ["kms:Decrypt", "kms:Encrypt", "kms:GenerateDataKey*", "kms:ReEncrypt*"]
    resources = ["*"]
    principals {
      type        = "*"
      identifiers = ["*"]
    }
    condition {
      test     = "ArnNotLike"
      variable = "aws:PrincipalArn"
      values   = local.people
    }
  }
}

resource "aws_kms_key" "mail_state" {
  description             = "OpenTofu state of the SSO-only stacks that hold a secret (infra/aws-mail-root, infra/cloudflare-tokens), aws_kms key provider; only by the account's people."
  enable_key_rotation     = true
  deletion_window_in_days = local.contract.identity.smtp.state_key_deletion_days
  policy                  = data.aws_iam_policy_document.mail_state_key.json
}

resource "aws_kms_alias" "mail_state" {
  name          = local.contract.identity.smtp.state_key_alias
  target_key_id = aws_kms_key.mail_state.key_id
}

# The same people-only key for every other SSO-only stack that holds a secret (contract ci.root.sso_secrets_reason):
# infra/cloudflare-tokens' state holds the API tokens it makes.
resource "aws_kms_alias" "sso_secrets_state" {
  name          = local.ci.root.sso_secrets_state_key_alias
  target_key_id = aws_kms_key.mail_state.key_id
}
