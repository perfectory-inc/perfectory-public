# The mail stack's state key (contract identity.smtp, W130c): infra/aws-mail-root's state holds the SES SMTP user's key
# and SMTP password, and every CI role may read the state bucket's objects, so OpenTofu encrypts that state with this
# key (aws_kms key provider), which only the SSO roles may use. The account's IAM administers it (AWS's default key
# policy statement), as the edge states' key; the deny keeps every other principal from its data operations.
data "aws_iam_policy_document" "mail_state_key" {
  statement {
    sid       = "TheAccountsIamAdministersTheKey"
    actions   = ["kms:*"]
    resources = ["*"]
    principals {
      type        = "AWS"
      identifiers = ["arn:aws:iam::${local.account}:root"]
    }
  }
  statement {
    sid       = "OnlyTheSsoRolesUseTheKey"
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
      values   = ["arn:aws:iam::${local.account}:${local.contract.identity.smtp.sso_roles}"]
    }
  }
}

resource "aws_kms_key" "mail_state" {
  description             = "OpenTofu state of infra/aws-mail-root (the SES SMTP user's key), aws_kms key provider; used by the SSO roles only."
  enable_key_rotation     = true
  deletion_window_in_days = local.contract.identity.smtp.state_key_deletion_days
  policy                  = data.aws_iam_policy_document.mail_state_key.json
}

resource "aws_kms_alias" "mail_state" {
  name          = local.contract.identity.smtp.state_key_alias
  target_key_id = aws_kms_key.mail_state.key_id
}
