# What an apply may do (root ADR-0627 §4): everything the plan reads, write the states and locks of the stacks
# CI applies (never this stack's), and create, change and delete what those stacks manage, by service.
#
# IAM is the one service where an apply could otherwise reach past the stacks: every role it creates or changes
# must carry the workload boundary (boundary.tf), it may touch only the contract's managed names, and it may not
# touch the CI identity itself (this stack), lift a boundary, or make a user or a key. So the most a merged change
# can grant a workload, or the apply role itself through a role it makes, is the boundary: everything but IAM's
# writes, the organization and the states. Within that ceiling the deny statements below are intent, not a wall:
# an apply needs no secret value and no shell in a task, so it is refused them.

locals {
  regional = ["ap-northeast-2"]
}

data "aws_iam_policy_document" "apply" {
  source_policy_documents = [data.aws_iam_policy_document.plan.json]

  # The states: read every one (the plan above), write only those of the stacks CI applies and their locks.
  statement {
    sid       = "WriteTheStatesCiApplies"
    actions   = ["s3:PutObject", "s3:DeleteObject"]
    resources = [for key in local.ci_state_keys : "${local.state_bucket}/${dirname(key)}/*"]
  }
  # The platform stack makes the state bucket (infra/aws main.tf) and keeps its settings.
  statement {
    sid = "KeepTheStateBucketSettings"
    actions = [
      "s3:PutBucketOwnershipControls",
      "s3:PutBucketPolicy",
      "s3:PutBucketPublicAccessBlock",
      "s3:PutBucketTagging",
      "s3:PutBucketVersioning",
      "s3:PutEncryptionConfiguration",
      "s3:PutLifecycleConfiguration",
    ]
    resources = [local.state_bucket]
  }

  # The network: the VPC, its subnets, routes, gateways, addresses and security groups (infra/aws main.tf, egress.tf).
  statement {
    sid = "ManageTheNetwork"
    actions = [
      "ec2:*Address",
      "ec2:*InternetGateway",
      "ec2:*NatGateway",
      "ec2:*Route",
      "ec2:*RouteTable",
      "ec2:*SecurityGroup*",
      "ec2:*Subnet",
      "ec2:*Vpc",
      "ec2:CreateTags",
      "ec2:DeleteTags",
      "ec2:ModifySubnetAttribute",
      "ec2:ModifyVpcAttribute",
      "ec2:ReplaceRouteTableAssociation",
    ]
    resources = ["*"]
    condition {
      test     = "StringEquals"
      variable = "aws:RequestedRegion"
      values   = local.regional
    }
  }

  # The services the stacks run on, in the account's Region. Logs only as groups and filters: no log event.
  statement {
    sid = "ManageTheServices"
    actions = [
      "cloudwatch:DeleteAlarms",
      "cloudwatch:PutMetricAlarm",
      "cloudwatch:TagResource",
      "cloudwatch:UntagResource",
      "cognito-idp:*",
      "ecs:*",
      "events:*",
      "lambda:*",
      "logs:CreateLogGroup",
      "logs:DeleteLogGroup",
      "logs:DeleteMetricFilter",
      "logs:DeleteRetentionPolicy",
      "logs:PutMetricFilter",
      "logs:PutRetentionPolicy",
      "logs:TagLogGroup",
      "logs:TagResource",
      "logs:UntagLogGroup",
      "logs:UntagResource",
      "rds:*",
      "secretsmanager:*",
      "servicediscovery:*",
      "sns:*",
    ]
    resources = ["*"]
    condition {
      test     = "StringEquals"
      variable = "aws:RequestedRegion"
      values   = local.regional
    }
  }
  # RDS and Secrets Manager use the account's AWS managed keys for what they encrypt.
  statement {
    sid       = "LetTheServicesUseTheirKeys"
    actions   = ["kms:CreateGrant", "kms:DescribeKey"]
    resources = ["*"]
    condition {
      test     = "StringEquals"
      variable = "kms:ViaService"
      values   = ["rds.${local.region}.amazonaws.com", "secretsmanager.${local.region}.amazonaws.com"]
    }
  }
  # A private DNS namespace is a Route 53 private hosted zone that Cloud Map makes with the caller's rights.
  statement {
    sid = "ManageThePrivateNamespaces"
    actions = [
      "route53:AssociateVPCWithHostedZone",
      "route53:ChangeResourceRecordSets",
      "route53:ChangeTagsForResource",
      "route53:CreateHealthCheck",
      "route53:CreateHostedZone",
      "route53:DeleteHealthCheck",
      "route53:DeleteHostedZone",
      "route53:DisassociateVPCFromHostedZone",
      "route53:UpdateHealthCheck",
    ]
    resources = ["*"]
  }
  # The alarm channel's configuration lives in the service's control Region (contract alarms.chatbot).
  statement {
    sid       = "ManageTheAlarmChannel"
    actions   = ["chatbot:*"]
    resources = ["*"]
    condition {
      test     = "StringEquals"
      variable = "aws:RequestedRegion"
      values   = [local.contract.alarms.chatbot.control_region]
    }
  }
  statement {
    sid       = "ManageTheBudget"
    actions   = ["budgets:ModifyBudget", "budgets:TagResource", "budgets:UntagResource"]
    resources = ["arn:aws:budgets::${local.account}:budget/${local.contract.budget.name}"]
  }

  # IAM: a role is made only with the boundary on it, and its policies change only while it carries the boundary.
  statement {
    sid       = "MakeRolesOnlyUnderTheBoundary"
    actions   = ["iam:AttachRolePolicy", "iam:CreateRole", "iam:DeleteRolePolicy", "iam:DetachRolePolicy", "iam:PutRolePermissionsBoundary", "iam:PutRolePolicy"]
    resources = local.managed_roles
    condition {
      test     = "StringEquals"
      variable = "iam:PermissionsBoundary"
      values   = [aws_iam_policy.workload_boundary.arn]
    }
  }
  # The role changes IAM's condition key does not cover, held to the managed names.
  statement {
    sid       = "ChangeTheManagedRoles"
    actions   = ["iam:DeleteRole", "iam:TagRole", "iam:UntagRole", "iam:UpdateAssumeRolePolicy", "iam:UpdateRole", "iam:UpdateRoleDescription"]
    resources = local.managed_roles
  }
  statement {
    sid       = "KeepTheManagedPolicies"
    actions   = ["iam:CreatePolicy", "iam:CreatePolicyVersion", "iam:DeletePolicy", "iam:DeletePolicyVersion", "iam:SetDefaultPolicyVersion", "iam:TagPolicy", "iam:UntagPolicy"]
    resources = local.managed_policies
  }
  statement {
    sid       = "HandTheManagedRolesToTheirServices"
    actions   = ["iam:PassRole"]
    resources = local.managed_roles
    condition {
      test     = "StringEquals"
      variable = "iam:PassedToService"
      values   = ["chatbot.amazonaws.com", "ecs-tasks.amazonaws.com", "events.amazonaws.com", "lambda.amazonaws.com"]
    }
  }
  statement {
    sid       = "LetTheServicesMakeTheirOwnRoles"
    actions   = ["iam:CreateServiceLinkedRole"]
    resources = ["*"]
    condition {
      test     = "StringEquals"
      variable = "iam:AWSServiceName"
      values   = ["ecs.amazonaws.com", "rds.amazonaws.com", "management.chatbot.amazonaws.com"]
    }
  }

  statement {
    sid         = "NeverTheCiIdentity"
    effect      = "Deny"
    not_actions = ["iam:Get*", "iam:List*"]
    resources   = local.ci_identity
  }
  statement {
    sid       = "NeverLiftABoundaryOrMakeAUserOrAKey"
    effect    = "Deny"
    actions   = ["iam:CreateAccessKey", "iam:CreateLoginProfile", "iam:CreateServiceSpecificCredential", "iam:CreateUser", "iam:DeleteRolePermissionsBoundary", "iam:DeleteUserPermissionsBoundary"]
    resources = ["*"]
  }
  statement {
    sid       = "NeverTheOrganization"
    effect    = "Deny"
    actions   = ["account:*", "organizations:*"]
    resources = ["*"]
  }
  statement {
    sid       = "NeverDropTheStateBucket"
    effect    = "Deny"
    actions   = ["s3:DeleteBucket", "s3:DeleteBucketPolicy"]
    resources = [local.state_bucket]
  }
  statement {
    sid       = "NoWorkloadData"
    effect    = "Deny"
    actions   = ["ecs:ExecuteCommand", "secretsmanager:BatchGetSecretValue", "secretsmanager:GetSecretValue"]
    resources = ["*"]
  }
}
