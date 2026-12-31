# The two permissions boundaries (AWS's pattern for delegating role creation: the creator may make a role only with
# a boundary on it, and may never edit or lift the boundary; IAM user guide, "Permissions boundaries for IAM
# entities", DelegatedUserBoundary's CreateOrChangeOnlyWithBoundary, NoBoundaryPolicyEdit and NoBoundaryUserDelete).
#
# - The ceiling: every role under ci.path carries it, and so does the IAM pipeline role. It is what CI
#   can ever grant itself: a merged change of infra/aws-ci may rewrite the CI roles' own policies, never past it. Every
#   deny a CI role must keep whatever its policies say is here (the fixed layer, the CI's roles themselves, the
#   boundaries, users and keys, trusts, the organization, the state bucket's settings, sharing, public secret policies,
#   a key's lockout check, workload data), not in infra/aws-ci, which the pipeline changes.
# - The workload boundary: every role of the stacks CI applies carries it. Nothing in IAM but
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
    "iam:Disable*",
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
  # This layer: its roles, the workload boundary, the two state keys, the canary's slot, the mail stack's secret and
  # both SSO states. Read, and used as they are for (the Cloudflare role encrypts the edge states with its key, the
  # canary role reads the slot, whose own policy lets no one else; a plan reads the state), never changed, handed on
  # or assumed (AWS's NoBoundaryPolicyEdit, widened to the whole layer). Its policies, GitHub's provider and the mail
  # stack's user are held by IamWritesOnlyOnTheManagedNames, which refuses every IAM write outside the managed names
  # (and nothing but IAM acts on them); the keys' aliases by their keys, as KMS checks an alias's key on every change of
  # the alias (KMS developer guide, Controlling access to aliases). test_aws_ci_ceiling.py holds each of them refused.
  # The ceiling is one managed policy of at most 6,144 characters (W130c: it outgrew aws-stack.py's 90%).
  statement {
    sid    = "NeverTheRoot"
    effect = "Deny"
    not_actions = [
      "iam:Get*",
      "iam:List*",
      "kms:Decrypt",
      "kms:Describe*",
      "kms:Encrypt",
      "kms:GenerateDataKey*",
      "kms:Get*",
      "kms:List*",
      "s3:GetObject",
      "secretsmanager:Describe*",
      "secretsmanager:Get*",
      "secretsmanager:List*",
    ]
    resources = [
      local.root_roles,
      local.workload_boundary,
      aws_kms_key.edge_state.arn,
      aws_secretsmanager_secret.canary_r2.arn,
      aws_kms_key.mail_state.arn,
      # The mail stack's secret (infra/aws-mail-root, SSO only), by name.
      "arn:aws:secretsmanager:${local.region}:${local.account}:secret:${local.contract.identity.smtp.secret}-*",
      "${local.state_bucket}/${dirname(local.contract.identity.smtp.state_key)}/*",
      "${local.state_bucket}/${dirname(local.ci.root.state_key)}/*",
      # What only a person's SSO session uses (contract ci.root.sso_secrets_reason): the SSO-only secrets and the token
      # stack's state (infra/cloudflare-tokens). The runtime tokens it writes are workload secrets like any other: no
      # CI role reads one (NoWorkloadData), and this policy is near its size limit.
      "arn:aws:secretsmanager:${local.region}:${local.account}:secret:${local.ci.root.sso_only_secret_prefix}*",
      "${local.state_bucket}/${dirname(local.ci.cloudflare.tokens.state_key)}/*",
    ]
  }
  # The CI's roles are this layer's too (roles.tf): who may assume one, its session and its boundary are never a CI
  # role's to change, only its policies (2026-12-05 review: a role the pipeline could make would trust anything).
  statement {
    sid       = "NeverTheCiRolesThemselves"
    effect    = "Deny"
    actions   = ["iam:CreateRole", "iam:DeleteRole", "iam:PassRole", "iam:PutRolePermissionsBoundary", "iam:TagRole", "iam:UntagRole", "iam:UpdateRole*"]
    resources = [local.ci_roles]
  }
  # The CI's policies and infra/aws-ci's state: only the IAM pipeline role writes them.
  statement {
    sid       = "OnlyTheIamPipelineChangesTheCi"
    effect    = "Deny"
    actions   = ["iam:Attach*", "iam:Create*", "iam:Delete*", "iam:Detach*", "iam:Put*", "iam:Set*", "iam:Tag*", "iam:Untag*", "iam:Update*", "s3:DeleteObject", "s3:PutObject"]
    resources = [local.ci_roles, local.ci_policies, "${local.state_bucket}/${dirname(local.ci.state_key)}/*"]
    condition {
      test     = "ArnNotEquals"
      variable = "aws:PrincipalArn"
      values   = [local.iam_role]
    }
  }
  # A role's policies change only with its boundary on it: a CI role's the ceiling, any other role's the workload
  # boundary, and only another role is made (with the workload boundary). Fails closed: a request without a boundary
  # has no iam:PermissionsBoundary, and StringNotEquals is true on a missing key.
  statement {
    sid       = "CiRolesOnlyUnderTheCeiling"
    effect    = "Deny"
    actions   = ["iam:AttachRolePolicy", "iam:DeleteRolePolicy", "iam:DetachRolePolicy", "iam:PutRolePolicy"]
    resources = [local.ci_roles]
    condition {
      test     = "StringNotEquals"
      variable = "iam:PermissionsBoundary"
      values   = [local.ceiling]
    }
  }
  statement {
    sid           = "OtherRolesOnlyUnderTheWorkloadBoundary"
    effect        = "Deny"
    actions       = ["iam:AttachRolePolicy", "iam:CreateRole", "iam:DeleteRolePolicy", "iam:DetachRolePolicy", "iam:PutRolePermissionsBoundary", "iam:PutRolePolicy"]
    not_resources = [local.ci_roles]
    condition {
      test     = "StringNotEquals"
      variable = "iam:PermissionsBoundary"
      values   = [local.workload_boundary]
    }
  }
  # IAM changes only the CI's own roles and policies, the stacks' managed names and the services' own roles.
  statement {
    sid           = "IamWritesOnlyOnTheManagedNames"
    effect        = "Deny"
    actions       = local.identity_writes
    not_resources = concat([local.ci_roles, local.ci_policies, local.service_linked_roles], local.managed_iam)
  }
  # The state bucket's settings are the SSO profile's (infra/aws-base main.tf makes them; a change to them is an SSO apply),
  # so no apply can open the states or shorten their history.
  statement {
    sid    = "NeverTheStateBucketSettings"
    effect = "Deny"
    actions = [
      "s3:DeleteBucket*",
      "s3:PutBucket*",
      "s3:PutEncryptionConfiguration",
      "s3:PutLifecycleConfiguration",
    ]
    resources = [local.state_bucket]
  }
  # Refused on every resource, in one statement:
  # - a resource policy that lets another principal in (contract ci.sharing): none of the stacks makes
  #   one but the secrets' own deny policies, which must block public access (SecretPoliciesBlockPublicAccess);
  # - a boundary lifted, a user, a key or a credential made (AWS's NoBoundaryUserDelete; SES's SMTP user is the SSO
  #   mail stack's, infra/aws-mail-root);
  # - a role's trust changed, the account or the organization: a trust is set when the role is made;
  #   orchestration/tests/test_aws_ci_identity.py holds every trust in the pull request, and a change
  #   of one is the SSO profile's.
  statement {
    sid       = "NoSharingUserKeyOrTrust"
    effect    = "Deny"
    actions   = concat(local.ci.sharing, ["account:*", "iam:CreateAccessKey", "iam:CreateLoginProfile", "iam:CreateServiceSpecificCredential", "iam:CreateUser", "iam:DeleteRolePermissionsBoundary", "iam:DeleteUserPermissionsBoundary", "iam:UpdateAssumeRolePolicy", "organizations:*"])
    resources = ["*"]
  }
  # A function's address takes signed calls alone; who may call it is the guard's (ai-node.tf
  # FunctionsOpenToCloudFrontAlone, for this policy's size). True on a missing key: an address that names no way is refused.
  statement {
    sid       = "FunctionUrlsAskForIam"
    effect    = "Deny"
    actions   = ["lambda:CreateFunctionUrlConfig"]
    resources = ["*"]
    condition {
      test     = "StringNotEquals"
      variable = "lambda:FunctionUrlAuthType"
      values   = ["AWS_IAM"]
    }
  }
  statement {
    sid       = "SecretPoliciesBlockPublicAccess"
    effect    = "Deny"
    actions   = ["secretsmanager:PutResourcePolicy"]
    resources = ["*"]
    condition {
      test     = "BoolIfExists"
      variable = "secretsmanager:BlockPublicPolicy"
      values   = ["false"]
    }
  }
  # A key's policy is written by the stack that makes it and held to this account by the pull request's test
  # (test_every_key_policy_of_a_ci_stack_lets_only_this_account_in); KMS's lockout check stays on.
  statement {
    sid       = "NoKeyPolicyLockoutBypass"
    effect    = "Deny"
    actions   = ["kms:CreateKey", "kms:PutKeyPolicy"]
    resources = ["*"]
    condition {
      test     = "Bool"
      variable = "kms:BypassPolicyLockoutSafetyCheck"
      values   = ["true"]
    }
  }
  # No CI role reads a workload's secret or opens a shell in a task: the canary role reads its one slot, and the
  # Cloudflare role the console's Access client at the Zitadel (contract staff.access.client_secret, W130c: the
  # identity-edge stack sets it on Access's OIDC identity provider), nothing else. Each slot's own policy refuses every
  # other reader (the canary's here, the Access client's in infra/aws identity-config.tf).
  statement {
    sid           = "NoWorkloadData"
    effect        = "Deny"
    actions       = ["ecs:ExecuteCommand", "secretsmanager:BatchGetSecretValue", "secretsmanager:GetSecretValue"]
    not_resources = [aws_secretsmanager_secret.canary_r2.arn, "arn:aws:secretsmanager:${local.region}:${local.account}:secret:${local.contract.staff.access.client_secret}-*"]
  }
}

resource "aws_iam_policy" "ceiling" {
  name        = local.ci.ceiling
  path        = local.ci.root.path
  description = "The permissions boundary of every CI role: the most CI can grant itself (root ADR-0640)."
  policy      = data.aws_iam_policy_document.ceiling.json
}

data "aws_iam_policy_document" "workload_boundary" {
  # What no merged change deletes for good (keep.tf).
  source_policy_documents = [data.aws_iam_policy_document.keep_workloads.json]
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
  # The account's trail (trail.tf): a workload role's policy is a CI stack's, so a merged change could grant one a
  # write to it; the guard holds the CI roles the same way (ai-node.tf NeverTheTrail).
  statement {
    sid       = "NeverTheTrail"
    effect    = "Deny"
    actions   = ["cloudtrail:Delete*", "cloudtrail:Put*", "cloudtrail:Remove*", "cloudtrail:Stop*", "cloudtrail:Update*", "s3:Delete*", "s3:Put*", "s3:Replicate*", "s3:Restore*"]
    resources = [local.trail_arn, local.trail_bucket, "${local.trail_bucket}/*"]
  }
  # The production checks' runner (check-runner.tf): a workload role's policy is a CI stack's, so a merged change could
  # grant one a write to it; the guard holds the CI roles the same way (ai-node.tf), whose plan reads them, and no role
  # of the stacks does, so here the services are refused whole. The runner's own role carries this boundary and uses its
  # connection and writes its log, so it alone is let through.
  statement {
    sid       = "NeverTheCheckRunner"
    effect    = "Deny"
    actions   = ["codebuild:*", "codeconnections:*", "codestar-connections:*"]
    resources = ["*"]
    condition {
      test     = "ArnNotEquals"
      variable = "aws:PrincipalArn"
      values   = ["arn:aws:iam::${local.account}:role${local.ci.root.path}${local.runner.role}"]
    }
  }
  statement {
    sid       = "NeverTheCheckRunnersLog"
    effect    = "Deny"
    actions   = local.check_runner_log_writes
    resources = [local.runner_log, "${local.runner_log}:*"]
    condition {
      test     = "ArnNotEquals"
      variable = "aws:PrincipalArn"
      values   = ["arn:aws:iam::${local.account}:role${local.ci.root.path}${local.runner.role}"]
    }
  }
  statement {
    sid       = "NoSharing"
    effect    = "Deny"
    actions   = concat(local.ci.sharing, ["lambda:AddPermission", "lambda:CreateFunctionUrlConfig", "secretsmanager:DeleteResourcePolicy", "secretsmanager:PutResourcePolicy", "s3:PutBucketAcl", "s3:PutBucketPolicy"])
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
  # A deployer's secrets and keys (deployers.tf) are used by the roles its stack makes, and its roles are handed on by
  # them alone, whatever a policy of another stack's role says. A run role of the members' is under the run path, which
  # the daemon hands on as every lane's.
  statement {
    sid       = "ADeployersSecretsAndKeysAreItsRoles"
    effect    = "Deny"
    actions   = ["kms:CreateGrant", "kms:Decrypt", "kms:GenerateDataKey*", "kms:ReEncrypt*", "secretsmanager:GetSecretValue"]
    resources = ["*"]
    condition {
      test     = "StringEquals"
      variable = local.deployer_tag
      values   = keys(local.deployers)
    }
    condition {
      test     = "ArnNotLike"
      variable = "aws:PrincipalArn"
      values   = flatten(values(local.deployer_roles))
    }
  }
  statement {
    sid       = "ADeployersRolesAreHandedOnByItsRoles"
    effect    = "Deny"
    actions   = ["iam:PassRole"]
    resources = [for deployer in local.deployers : "arn:aws:iam::${local.account}:role${deployer.role_paths[0]}*"]
    condition {
      test     = "ArnNotLike"
      variable = "aws:PrincipalArn"
      values   = flatten(values(local.deployer_roles))
    }
  }
  # The AI node: a role the stacks make gets no shell by Systems Manager, writes no document, makes no
  # association or activation and never holds the node's role, so none steps around the guard the CI roles carry
  # (ai-node.tf ai_node_guard). The node's own role carries this boundary too and needs none of it. By wildcard, for the
  # policy's size: RegisterTa* is a maintenance window's target and task.
  statement {
    sid    = "NoSystemsManagerShellOrNodeChange"
    effect = "Deny"
    actions = [
      "ssm:Create*",
      "ssm:DeleteDocument",
      "ssm:ModifyDocumentPermission",
      "ssm:RegisterTa*",
      "ssm:ResumeSession",
      "ssm:SendCommand",
      "ssm:Start*",
      "ssm:UpdateAssociation",
      "ssm:UpdateDocument*",
      "ssm:UpdateMaintenanceWindow*",
    ]
    resources = ["*"]
  }
  statement {
    sid       = "NoAiNodeRole"
    effect    = "Deny"
    actions   = ["iam:PassRole"]
    resources = [local.ai_node_role]
  }
}

# Made by infra/aws-ci until this fixed layer took it over, under the same name and path, and adopted as it was.
resource "aws_iam_policy" "workload_boundary" {
  name        = local.ci.boundary
  path        = local.ci.path
  description = "The permissions boundary of every role the stacks CI applies make (root ADR-0627)."
  policy      = data.aws_iam_policy_document.workload_boundary.json
}
