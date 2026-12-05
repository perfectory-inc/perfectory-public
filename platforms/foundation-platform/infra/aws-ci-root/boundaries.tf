# The two permissions boundaries (AWS's pattern for delegating role creation: the creator may make a role only with
# a boundary on it, and may never edit or lift the boundary; IAM user guide, "Permissions boundaries for IAM
# entities", DelegatedUserBoundary's CreateOrChangeOnlyWithBoundary, NoBoundaryPolicyEdit and NoBoundaryUserDelete).
#
# - The ceiling (root ADR-0640): every role under ci.path carries it, and so does the IAM pipeline role. It is what CI
#   can ever grant itself: a merged change of infra/aws-ci may rewrite the CI roles' own policies, never past it.
# - The workload boundary (root ADR-0627 §4): every role of the stacks CI applies carries it. Nothing in IAM but
#   reading and handing a role to a service, nothing of the organization or the account, nothing of the states, never
#   a CI role, and no resource policy that opens a resource to another principal. No workload of the stacks needs
#   more: none writes IAM (the Dagster role passes run roles, which iam:PassRole does), none reads a state, none
#   writes a resource policy.
#
# Both are this layer's, so no role under either may change either (the ceiling's NeverTheRootsIdentity).

locals {
  # Every IAM action that changes something. Reading IAM, iam:PassRole and simulating stay with the roles' own policies.
  identity_writes = [
    "iam:Add*",
    "iam:Attach*",
    "iam:Change*",
    "iam:Create*",
    "iam:Deactivate*",
    "iam:Delete*",
    "iam:Detach*",
    "iam:Enable*",
    "iam:Put*",
    "iam:Remove*",
    "iam:Reset*",
    "iam:Resync*",
    "iam:Set*",
    "iam:Tag*",
    "iam:Untag*",
    "iam:Update*",
    "iam:Upload*",
  ]
}

data "aws_iam_policy_document" "ceiling" {
  statement {
    sid       = "TheRolesOwnPoliciesDecide"
    actions   = ["*"]
    resources = ["*"]
  }
  # This layer's roles, its policies, the workload boundary and GitHub's provider: read, never changed, handed on or
  # assumed (AWS's NoBoundaryPolicyEdit, widened to the whole layer).
  statement {
    sid         = "NeverTheRootsIdentity"
    effect      = "Deny"
    not_actions = ["iam:Get*", "iam:List*"]
    resources   = [local.root_roles, local.root_policies, local.workload_boundary, local.oidc_provider]
  }
  # The edge states' key: read and used (the Cloudflare role encrypts the edge states with it), never managed.
  statement {
    sid         = "NeverTheRootsKey"
    effect      = "Deny"
    not_actions = ["kms:Decrypt", "kms:Describe*", "kms:Encrypt", "kms:GenerateDataKey*", "kms:Get*", "kms:List*"]
    resources   = [aws_kms_key.edge_state.arn, aws_kms_alias.edge_state.arn]
  }
  # The canary's slot: read (the slot's own policy lets only the canary role read its value), never written.
  statement {
    sid         = "NeverTheRootsSlot"
    effect      = "Deny"
    not_actions = ["secretsmanager:DescribeSecret", "secretsmanager:GetResourcePolicy", "secretsmanager:GetSecretValue", "secretsmanager:ListSecretVersionIds"]
    resources   = [aws_secretsmanager_secret.canary_r2.arn]
  }
  # This layer's state: a plan reads it, only the SSO profile writes it.
  statement {
    sid         = "NeverTheRootsState"
    effect      = "Deny"
    not_actions = ["s3:GetObject"]
    resources   = ["${local.state_bucket}/${dirname(local.ci.root.state_key)}/*"]
  }
  # A role is made, and its policies change, only with one of the two boundaries on it (fails closed: a request
  # without a boundary has no iam:PermissionsBoundary, and StringNotEquals is true on a missing key).
  statement {
    sid       = "RolesOnlyUnderABoundary"
    effect    = "Deny"
    actions   = ["iam:AttachRolePolicy", "iam:CreateRole", "iam:DeleteRolePolicy", "iam:DetachRolePolicy", "iam:PutRolePermissionsBoundary", "iam:PutRolePolicy"]
    resources = ["*"]
    condition {
      test     = "StringNotEquals"
      variable = "iam:PermissionsBoundary"
      values   = [local.ceiling, local.workload_boundary]
    }
  }
  # IAM changes only the CI's own roles and policies, the stacks' managed names and the services' own roles.
  statement {
    sid           = "IamWritesOnlyOnTheManagedNames"
    effect        = "Deny"
    actions       = local.identity_writes
    not_resources = concat([local.ci_roles, local.ci_policies, local.service_linked_roles], local.managed_roles, local.managed_policies, local.managed_instance_profiles)
  }
  statement {
    sid       = "NeverLiftABoundaryOrMakeAUserOrAKey"
    effect    = "Deny"
    actions   = ["iam:CreateAccessKey", "iam:CreateLoginProfile", "iam:CreateServiceSpecificCredential", "iam:CreateUser", "iam:DeleteRolePermissionsBoundary", "iam:DeleteUserPermissionsBoundary"]
    resources = ["*"]
  }
  # A role's trust is set when it is made (root ADR-0627 §4, root ADR-0640 D5): orchestration/tests/test_aws_ci_identity.py
  # holds every trust in the pull request, and a change of one is the SSO profile's.
  statement {
    sid       = "NeverATrustChangeOrTheOrganization"
    effect    = "Deny"
    actions   = ["account:*", "iam:UpdateAssumeRolePolicy", "organizations:*"]
    resources = ["*"]
  }
  # The state bucket's settings are the SSO profile's (infra/aws main.tf makes them; a change to them is an SSO apply),
  # so no apply can open the states or shorten their history.
  statement {
    sid    = "NeverTheStateBucketSettings"
    effect = "Deny"
    actions = [
      "s3:DeleteBucket",
      "s3:DeleteBucketPolicy",
      "s3:PutBucketAcl",
      "s3:PutBucketOwnershipControls",
      "s3:PutBucketPolicy",
      "s3:PutBucketPublicAccessBlock",
      "s3:PutBucketVersioning",
      "s3:PutEncryptionConfiguration",
      "s3:PutLifecycleConfiguration",
    ]
    resources = [local.state_bucket]
  }
}

resource "aws_iam_policy" "ceiling" {
  name        = local.ci.ceiling
  path        = local.ci.root.path
  description = "The permissions boundary of every CI role: the most CI can grant itself (root ADR-0640)."
  policy      = data.aws_iam_policy_document.ceiling.json
}

data "aws_iam_policy_document" "workload_boundary" {
  statement {
    sid       = "TheRolesOwnPoliciesDecide"
    actions   = ["*"]
    resources = ["*"]
  }
  statement {
    sid       = "NoIdentityWrites"
    effect    = "Deny"
    actions   = local.identity_writes
    resources = ["*"]
  }
  statement {
    sid       = "NoOrganizationOrAccount"
    effect    = "Deny"
    actions   = ["account:*", "organizations:*"]
    resources = ["*"]
  }
  statement {
    sid       = "NoState"
    effect    = "Deny"
    actions   = ["s3:*"]
    resources = [local.state_bucket, "${local.state_bucket}/*"]
  }
  statement {
    sid       = "NoSharing"
    effect    = "Deny"
    actions   = concat(local.ci.sharing, ["secretsmanager:DeleteResourcePolicy", "secretsmanager:PutResourcePolicy", "s3:PutBucketAcl", "s3:PutBucketPolicy"])
    resources = ["*"]
  }
  # A backup copy leaves only for a vault of this account (W130 security review: a plan's copy_action names any vault,
  # so the role AWS Backup copies with is held here, whatever a plan says). backup:CopyTargets: the destination vaults
  # of CopyFromBackupVault (Service Authorization Reference, AWS Backup condition keys).
  statement {
    sid       = "NoBackupCopyOutOfTheAccount"
    effect    = "Deny"
    actions   = ["backup:CopyFromBackupVault"]
    resources = ["*"]
    condition {
      test     = "ForAnyValue:StringNotLike"
      variable = "backup:CopyTargets"
      values   = ["arn:aws:backup:*:${local.account}:backup-vault:*"]
    }
  }
  # Fail closed: a copy whose request carries no destination is refused too (ForAnyValue is false on a missing key).
  # Every role AWS Backup can be given carries this boundary: the apply passes only the managed roles, made only with
  # it (infra/aws-ci apply.tf MakeRolesOnlyUnderTheBoundary, HandTheManagedRolesToTheirServices).
  statement {
    sid       = "NoBackupCopyWithoutADestination"
    effect    = "Deny"
    actions   = ["backup:CopyFromBackupVault"]
    resources = ["*"]
    condition {
      test     = "Null"
      variable = "backup:CopyTargets"
      values   = ["true"]
    }
  }
  statement {
    sid       = "NoCiRole"
    effect    = "Deny"
    actions   = ["sts:AssumeRole", "sts:AssumeRoleWithWebIdentity", "sts:TagSession"]
    resources = [local.ci_roles, local.root_roles]
  }
}

# Made by infra/aws-ci until root ADR-0640, under the same name and path.
import {
  to = aws_iam_policy.workload_boundary
  id = local.workload_boundary
}

resource "aws_iam_policy" "workload_boundary" {
  name        = local.ci.boundary
  path        = local.ci.path
  description = "The permissions boundary of every role the stacks CI applies make (root ADR-0627)."
  policy      = data.aws_iam_policy_document.workload_boundary.json
}
