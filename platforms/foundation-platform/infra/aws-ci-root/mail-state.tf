# The mail stack's state key (contract identity.smtp, W130c): infra/aws-mail-root's state holds the SES SMTP user's key
# and SMTP password, and every CI role may read the state bucket's objects, so OpenTofu encrypts that state with this
# key (aws_kms key provider). The account's root keeps the key's administration (AWS's default key policy statement,
# which also keeps the key from becoming unmanageable), and no machine role may use it: the CI's roles, this layer's and
# every role under the managed names (the stacks' workloads) are the principals this layer already holds apart
# (main.tf), so the person applying (the admin profile's OrganizationAccountAccessRole, or an SSO role) uses it by
# their own IAM policy, as with the edge states' key.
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
    sid       = "NoMachineRoleUsesTheKey"
    effect    = "Deny"
    actions   = ["kms:Decrypt", "kms:Encrypt", "kms:GenerateDataKey*", "kms:ReEncrypt*"]
    resources = ["*"]
    principals {
      type        = "*"
      identifiers = ["*"]
    }
    condition {
      test     = "ArnLike"
      variable = "aws:PrincipalArn"
      values   = local.machine_roles
    }
  }
}

resource "aws_kms_key" "mail_state" {
  description             = "OpenTofu state of infra/aws-mail-root (the SES SMTP user's key), aws_kms key provider; never by a machine role."
  enable_key_rotation     = true
  deletion_window_in_days = local.contract.identity.smtp.state_key_deletion_days
  policy                  = data.aws_iam_policy_document.mail_state_key.json
}

resource "aws_kms_alias" "mail_state" {
  name          = local.contract.identity.smtp.state_key_alias
  target_key_id = aws_kms_key.mail_state.key_id
}
