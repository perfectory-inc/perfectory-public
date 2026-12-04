# The ceiling of every role the stacks CI applies make (root ADR-0627 §4; AWS's pattern for delegating role
# creation: the creator may make a role only with this boundary on it). A role's own policies say what it does;
# the boundary only bounds them: nothing in IAM but reading and handing a role to a service, nothing of the
# organization or the account, nothing of the states, never the CI roles, and no resource policy that opens a
# resource to another principal. No workload of the stacks needs more: none writes IAM (the Dagster role passes run
# roles, which iam:PassRole does), none reads a state, none writes a resource policy.

data "aws_iam_policy_document" "workload_boundary" {
  statement {
    sid       = "TheRolesOwnPoliciesDecide"
    actions   = ["*"]
    resources = ["*"]
  }
  # Every IAM action that changes something. Reading IAM, iam:PassRole and simulating stay with the roles' own policies.
  statement {
    sid    = "NoIdentityWrites"
    effect = "Deny"
    actions = [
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
    actions   = concat(local.sharing, ["secretsmanager:DeleteResourcePolicy", "secretsmanager:PutResourcePolicy", "s3:PutBucketAcl", "s3:PutBucketPolicy"])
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
  # it (apply.tf MakeRolesOnlyUnderTheBoundary, HandTheManagedRolesToTheirServices).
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
    resources = ["arn:aws:iam::${local.account}:role${local.ci.path}*"]
  }
}

resource "aws_iam_policy" "workload_boundary" {
  name        = local.ci.boundary
  path        = local.ci.path
  description = "The permissions boundary of every role the stacks CI applies make (root ADR-0627)."
  policy      = data.aws_iam_policy_document.workload_boundary.json
}
