# What an apply may do: everything the plan reads, write the states and locks of the stacks
# CI applies (never this stack's), and create, change and delete what those stacks manage, by service.
#
# IAM is the one service where an apply could otherwise reach past the stacks: every role it creates or changes
# must carry the workload boundary (infra/aws-ci-root boundaries.tf; every role of the stacks has carried it since the
# bootstrap's SSO apply, and no one may lift it), it may touch only the contract's managed names, and it may not touch
# the CI identity itself. So the most a merged change can grant a workload, or the apply role itself through a role it
# makes, is the boundary: everything but IAM's writes, the organization, the states and sharing a resource with
# another account. The apply role carries the ceiling, which refuses it the fixed layer, a role
# without a boundary, a user or a key, a trust change, the organization and the state bucket's settings, so no apply
# can open the states or shorten their history whatever the policies below say. An apply needs no secret value from Secrets Manager and no shell in a
# task, and makes no resource policy that lets another account in, so it is refused those too. The values it
# does write and read back are the stacks' SSM parameters (under the managed names), which its states hold
# anyway; their key's policy, not this one, lets it encrypt and decrypt them, and only through SSM.
# No ssm:* here: SendCommand and StartSession would be a shell.

locals {
  regional = ["ap-northeast-2"]
  # The account that publishes fck-nat's images (https://github.com/RaJiska/terraform-aws-fck-nat v1.6.1 ec2.tf).
  fck_nat_image_owner = "568608671756"
}

# The services the stacks run on, and the states of the stacks CI applies (roles.tf attaches it to the apply role).
data "aws_iam_policy_document" "apply_services" {
  # The states: read every one (the plan above), write only those of the stacks CI applies and their locks.
  statement {
    sid       = "WriteTheStatesCiApplies"
    actions   = ["s3:PutObject", "s3:DeleteObject"]
    resources = [for key in local.ci_state_keys : "${local.state_bucket}/${dirname(key)}/*"]
  }

  # The VPC's S3 gateway endpoint (infra/aws work.tf, W140): the only endpoint the stacks make, so the three calls by
  # name, not the endpoint services or their connections.
  statement {
    sid       = "ManageTheGatewayEndpoint"
    actions   = ["ec2:CreateVpcEndpoint", "ec2:DeleteVpcEndpoints", "ec2:ModifyVpcEndpoint"]
    resources = ["*"]
    condition {
      test     = "StringEquals"
      variable = "aws:RequestedRegion"
      values   = local.regional
    }
  }

  # The network: the VPC, its subnets, routes, gateways, addresses and security groups (infra/aws-base main.tf, egress.tf).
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
      "ec2:*SubnetCidrBlock",
      "ec2:*Vpc",
      "ec2:*VpcCidrBlock",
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
      "application-autoscaling:DeleteScalingPolicy",
      "application-autoscaling:DeregisterScalableTarget",
      "application-autoscaling:PutScalingPolicy",
      "application-autoscaling:RegisterScalableTarget",
      "application-autoscaling:TagResource",
      "application-autoscaling:UntagResource",
      "cloudwatch:DeleteAlarms",
      "cloudwatch:PutMetricAlarm",
      "cloudwatch:TagResource",
      "cloudwatch:UntagResource",
      "cognito-idp:*",
      "compute-optimizer:GetEnrollmentStatus",
      "compute-optimizer:UpdateEnrollmentStatus",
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

  # SQS by name, not whole: the queues the stacks make under the managed names (the photo purge's, infra/aws
  # listing-api.tf). No message: what a queue carries is its consumers'.
  statement {
    sid       = "KeepTheQueues"
    actions   = ["sqs:CreateQueue", "sqs:DeleteQueue", "sqs:GetQueueAttributes", "sqs:GetQueueUrl", "sqs:ListQueueTags", "sqs:SetQueueAttributes", "sqs:TagQueue", "sqs:UntagQueue"]
    resources = [for name in local.ci.managed_names : "arn:aws:sqs:${local.region}:${local.account}:${name}-*"]
  }

  # EventBridge Scheduler by name, not whole: the schedules the stacks make under the managed names in the default
  # group (the edge probe's, infra/aws edge-probe.tf).
  statement {
    sid       = "KeepTheSchedules"
    actions   = ["scheduler:CreateSchedule", "scheduler:DeleteSchedule", "scheduler:GetSchedule", "scheduler:TagResource", "scheduler:UntagResource", "scheduler:UpdateSchedule"]
    resources = [for name in local.ci.managed_names : "arn:aws:scheduler:${local.region}:${local.account}:schedule/default/${name}-*"]
  }

  # Step Functions by name, not whole (the W128 L3 review): the state machines the stacks make under the managed names
  # (the production checks' launcher, infra/aws check.tf). Checking a definition has no resource.
  statement {
    sid       = "KeepTheStateMachines"
    actions   = ["states:CreateStateMachine", "states:DeleteStateMachine", "states:DescribeStateMachine", "states:ListStateMachineVersions", "states:ListTagsForResource", "states:TagResource", "states:UntagResource", "states:UpdateStateMachine"]
    resources = flatten([for name in local.ci.managed_names : "arn:aws:states:${local.region}:${local.account}:stateMachine:${name}-*"])
  }
  statement {
    sid       = "CheckAStateMachinesDefinition"
    actions   = ["states:ValidateStateMachineDefinition"]
    resources = ["*"]
    condition {
      test     = "StringEquals"
      variable = "aws:RequestedRegion"
      values   = local.regional
    }
  }

  # RDS, Secrets Manager and AWS Backup use the account's AWS managed keys for what they encrypt (a vault: AWS
  # Backup developer guide, "Access control", CreateBackupVault). The keys' own policies let the account's principals
  # encrypt and decrypt through those services, so only the grant is named here.
  statement {
    sid       = "LetTheServicesUseTheirKeys"
    actions   = ["kms:CreateGrant", "kms:DescribeKey"]
    resources = ["*"]
    condition {
      test     = "StringEquals"
      variable = "kms:ViaService"
      values   = ["backup.${local.region}.amazonaws.com", "rds.${local.region}.amazonaws.com", "secretsmanager.${local.region}.amazonaws.com"]
    }
  }

  # EC2 tags: set when a resource is made (ec2:CreateAction: the create call itself is what is authorized), or changed
  # on a resource that already carries the project's tag. No tag reaches a resource the stacks did not make, so the
  # project's tag is something the statements below can rely on (W128 L3 review, 2026-12-04).
  statement {
    sid       = "TagAResourceAsItIsMade"
    actions   = ["ec2:CreateTags"]
    resources = ["*"]
    condition {
      test     = "Null"
      variable = "ec2:CreateAction"
      values   = ["false"]
    }
  }
  statement {
    sid       = "RetagTheProjectsResources"
    actions   = ["ec2:CreateTags", "ec2:DeleteTags"]
    resources = ["*"]
    condition {
      test     = "StringEquals"
      variable = "aws:ResourceTag/project"
      values   = [local.contract.tags.project]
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

  # The platform's backups (contract backup, infra/aws-base/backup.tf): its vaults, plan, selection and restore testing, in
  # the account's Region and the copy's (W130), by name: no job is started from here (a copy, a backup or a restore
  # runs only by the plan, with the backup role, whose boundary keeps a copy in the account: NoBackupCopyOutOfTheAccount),
  # no recovery point is deleted and no vault's lock is lifted (SetTheVaultsOneLock). A vault's access or sharing policy and a restore access vault
  # would let another account in: NoSharingWithAnotherAccount refuses them (W130 security review).
  statement {
    sid = "KeepTheBackups"
    actions = [
      "backup:CreateBackupPlan",
      "backup:CreateBackupSelection",
      "backup:CreateBackupVault",
      "backup:CreateRestoreTestingPlan",
      "backup:CreateRestoreTestingSelection",
      "backup:DeleteBackupPlan",
      "backup:DeleteBackupSelection",
      "backup:DeleteBackupVault",
      "backup:DeleteRestoreTestingPlan",
      "backup:DeleteRestoreTestingSelection",
      "backup:TagResource",
      "backup:UntagResource",
      "backup:UpdateBackupPlan",
      "backup:UpdateRestoreTestingPlan",
      "backup:UpdateRestoreTestingSelection",
      "backup-storage:MountCapsule",
    ]
    resources = ["*"]
    condition {
      test     = "StringEquals"
      variable = "aws:RequestedRegion"
      values   = [local.region]
    }
  }

  # The vault's governance lock (contract backup.lock_reason): set to the contract's two numbers and nothing else, never
  # with ChangeableForDays (compliance mode, irreversible). No role here may lift it (DeleteBackupVaultLockConfiguration).
  statement {
    sid       = "SetTheVaultsOneLock"
    actions   = ["backup:PutBackupVaultLockConfiguration"]
    resources = ["arn:aws:backup:${local.region}:${local.account}:backup-vault:${local.contract.backup.vault}"]
    condition {
      test     = "NumericEquals"
      variable = "backup:MinRetentionDays"
      values   = [local.contract.backup.daily.retention_days]
    }
    condition {
      test     = "NumericEquals"
      variable = "backup:MaxRetentionDays"
      values   = [local.contract.backup.monthly.delete_after_days]
    }
    condition {
      test     = "Null"
      variable = "backup:ChangeableForDays"
      values   = ["true"]
    }
  }
}

# The stacks' S3 buckets, each made and kept by its name. The policy keeps its old name and description (it held the
# by-PNU shadow's grants, which went with the shadow, 2026-12-16): a changed description replaces a managed policy.
data "aws_iam_policy_document" "apply_serving" {
  # Here, not in the services' policy: that one reached 5,651 of its 6,144 characters with the customer photo copy
  # (aws-plan 2026-12-19 23:42Z, past aws-stack.py's 90% margin). The apply role holds 8 policies here and 3 of the fixed
  # layer's (ReadOnlyAccess, its reads, the AI node's guard); aws-stack.py over_attached holds them to the account's
  # quota on every plan.
  # The audit chain's bucket (infra/aws-base audit.tf), made and kept by its name. No bucket policy: the
  # ceiling refuses one (NoSharingUserKeyOrTrust), and none is needed (only IAM policies of this account name the bucket).
  statement {
    sid       = "KeepTheAuditBucket"
    actions   = ["s3:CreateBucket", "s3:PutBucketOwnershipControls", "s3:PutBucketPublicAccessBlock", "s3:PutBucketTagging", "s3:PutBucketVersioning", "s3:PutEncryptionConfiguration"]
    resources = [local.audit_bucket]
  }
  # The load test's results bucket (infra/aws check.tf), made and kept by its name, its objects
  # expired by its lifecycle rule; no object in it is the apply role's.
  statement {
    sid       = "KeepTheLoadResultsBucket"
    actions   = ["s3:CreateBucket", "s3:PutBucketOwnershipControls", "s3:PutBucketPublicAccessBlock", "s3:PutBucketTagging", "s3:PutEncryptionConfiguration", "s3:PutLifecycleConfiguration"]
    resources = [local.load_results_bucket]
  }
  # No object in it: the GitHub events are written by their own role (audit.tf),
  # so the role the audit chain watches writes none of its own inputs.

  # The work store's bucket (infra/aws work.tf, W140), made and kept by its name, its lifecycle included. No bucket policy
  # (the ceiling refuses one), no object: the lanes' run roles write their own prefixes.
  statement {
    sid       = "KeepTheWorkBucket"
    actions   = ["s3:CreateBucket", "s3:PutBucketOwnershipControls", "s3:PutBucketPublicAccessBlock", "s3:PutBucketTagging", "s3:PutEncryptionConfiguration", "s3:PutLifecycleConfiguration"]
    resources = [local.work_bucket]
  }

  # The customers' listing photos' copy (infra/aws customer-photos.tf) and the members' data keys (infra/aws
  # member-keys.tf), each made and kept by its name: no bucket policy, no object, no delete (the member roles create keys,
  # the erasure run deletes them).
  statement {
    sid       = "KeepTheCustomerPhotoCopy"
    actions   = ["s3:CreateBucket", "s3:PutBucketOwnershipControls", "s3:PutBucketPublicAccessBlock", "s3:PutBucketTagging", "s3:PutBucketVersioning", "s3:PutEncryptionConfiguration", "s3:PutLifecycleConfiguration"]
    resources = [local.customer_photo_copy, local.member_keys_bucket]
  }

  # The members' papers (infra/aws member-papers.tf), whose versions this role may not turn on: what is painted over or
  # deleted there is gone. The customers' mail (infra/aws inquiries.tf): its bucket, made and kept by its name, and the
  # receipt rule that fills it. SES's receipt rules have no resource to name.
  statement {
    sid       = "KeepTheInquiryBucket"
    actions   = ["s3:CreateBucket", "s3:PutBucketOwnershipControls", "s3:PutBucketPublicAccessBlock", "s3:PutBucketTagging", "s3:PutEncryptionConfiguration", "s3:PutLifecycleConfiguration"]
    resources = [local.inquiry_bucket, local.member_papers_bucket]
  }
  statement {
    sid       = "KeepTheInquiryReceipt"
    actions   = ["ses:CreateReceiptRule", "ses:CreateReceiptRuleSet", "ses:DeleteReceiptRule", "ses:DeleteReceiptRuleSet", "ses:DescribeActiveReceiptRuleSet", "ses:DescribeReceiptRule", "ses:DescribeReceiptRuleSet", "ses:SetActiveReceiptRuleSet", "ses:UpdateReceiptRule"]
    resources = ["*"]
    condition {
      test     = "StringEquals"
      variable = "aws:RequestedRegion"
      values   = local.regional
    }
  }

  # The partners' way in (infra/aws api-keys.tf): its REST API, keys and usage plans. The service's wildcard, since a stage
  # made with the provider's default tags asks apigateway:TagResource, which IAM's policy validation does not know.
  statement {
    sid       = "ManageThePartnersApi"
    actions   = ["apigateway:*"]
    resources = [for path in ["/restapis", "/restapis/*", "/apikeys", "/apikeys/*", "/usageplans", "/usageplans/*", "/tags/*"] : "arn:aws:apigateway:${local.region}::${path}"]
    condition {
      test     = "StringEquals"
      variable = "aws:RequestedRegion"
      values   = [local.region]
    }
  }
}

# What watches the account and tells the team: the alarm channel, the budget, Cost Anomaly Detection and IAM Access
# Analyzer (W141). Its own
# policy, apart from the services': the services' managed policy had reached 5,791 of its 6,144 characters with the
# anomaly monitor's grant, past aws-stack.py's 90% margin, and every apply of the CI's own permissions failed from
# 2026-12-12 until it moved here (roles.tf: a role takes 10 managed policies; the apply role holds 7 and the fixed
# layer's 2 reads).
data "aws_iam_policy_document" "apply_watch" {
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

  # The one rule outside the account's Region: it carries the alarms of us-east-1 (CloudFront's metrics are there alone)
  # to this Region's bus (infra/aws-base alarm-channel.tf alarm_state_global).
  statement {
    sid       = "RelayTheGlobalAlarms"
    actions   = ["events:DeleteRule", "events:PutRule", "events:PutTargets", "events:RemoveTargets", "events:TagResource", "events:UntagResource"]
    resources = ["arn:aws:events:us-east-1:${local.account}:rule/${local.contract.alarms.topic}-state"]
  }

  # The root user's sign-in is recorded in one of these Regions, and a rule in each sends it to this Region's bus
  # (infra/aws keep-alarm.tf).
  statement {
    sid       = "RelayTheRootSignIn"
    actions   = ["events:DeleteRule", "events:PutRule", "events:PutTargets", "events:RemoveTargets", "events:TagResource", "events:UntagResource"]
    resources = [for region in ["us-east-1", "us-east-2", "us-west-2"] : "arn:aws:events:${region}:${local.account}:rule/${local.contract.tags.project}-root-sign-in"]
  }

  statement {
    sid       = "ManageTheBudget"
    actions   = ["budgets:ModifyBudget", "budgets:TagResource", "budgets:UntagResource"]
    resources = [for name in [local.contract.budget.name, local.contract.ci.check.runner.budget.name] : "arn:aws:budgets::${local.account}:budget/${name}"]
  }

  # Cost Anomaly Detection's monitor and its subscription (infra/aws-base cost-anomaly.tf, W141). Cost Explorer is global:
  # its calls are made in us-east-1, so no Region condition; its ARNs carry an id AWS picks, not a name.
  statement {
    sid = "KeepTheCostAnomalyMonitor"
    actions = ["ce:CreateAnomalyMonitor", "ce:UpdateAnomalyMonitor", "ce:DeleteAnomalyMonitor", "ce:CreateAnomalySubscription",
    "ce:UpdateAnomalySubscription", "ce:DeleteAnomalySubscription", "ce:TagResource", "ce:UntagResource"]
    resources = ["arn:aws:ce::${local.account}:anomalymonitor/*", "arn:aws:ce::${local.account}:anomalysubscription/*"]
  }

  # IAM Access Analyzer's external-access analyzer of the account (infra/aws-base access-analyzer.tf, W141), by the managed
  # names. Its findings are read with ReadOnlyAccess; the analyzer makes its
  # service-linked role (apply_identity, LetTheServicesMakeTheirOwnRoles).
  statement {
    sid       = "KeepTheAccessAnalyzer"
    actions   = ["access-analyzer:CreateAnalyzer", "access-analyzer:DeleteAnalyzer", "access-analyzer:GetAnalyzer", "access-analyzer:ListTagsForResource", "access-analyzer:TagResource", "access-analyzer:UntagResource"]
    resources = [for name in local.ci.managed_names : "arn:aws:access-analyzer:${local.region}:${local.account}:analyzer/${name}-*"]
  }
}

# The stacks' SSM parameters and the customer managed keys they make.
data "aws_iam_policy_document" "apply_keys" {
  # The stacks' SSM parameters (ReadOnlyAccess reads them back under the managed names alone, infra/aws-ci-root
  # reads.tf OnlyTheStacksParameters), by the managed names.
  statement {
    sid       = "WriteTheStacksParameters"
    actions   = ["ssm:AddTagsToResource", "ssm:DeleteParameter", "ssm:PutParameter", "ssm:RemoveTagsFromResource"]
    resources = local.managed_parameters
  }

  # The customer managed keys the stacks make (the parameters' key): made only with the project's tag, kept only
  # while they carry it, and named only under the managed names. Their use is each key's own policy: no
  # cryptographic action is granted here. The CI identity's own key (the edge states') carries the tag too and is
  # denied by the ceiling (infra/aws-ci-root boundaries.tf NeverTheRootsKey).
  statement {
    sid       = "MakeKeysOnlyWithTheProjectsTag"
    actions   = ["kms:CreateKey", "kms:TagResource"]
    resources = ["*"]
    condition {
      test     = "StringEquals"
      variable = "aws:RequestedRegion"
      values   = local.regional
    }
    condition {
      test     = "StringEquals"
      variable = "aws:RequestTag/project"
      values   = [local.contract.tags.project]
    }
  }

  statement {
    sid = "KeepTheProjectsKeys"
    actions = [
      "kms:CancelKeyDeletion",
      "kms:CreateAlias",
      "kms:DeleteAlias",
      "kms:DisableKeyRotation",
      "kms:EnableKeyRotation",
      "kms:PutKeyPolicy",
      "kms:ScheduleKeyDeletion",
      "kms:TagResource",
      "kms:UntagResource",
      "kms:UpdateAlias",
      "kms:UpdateKeyDescription",
    ]
    resources = ["arn:aws:kms:${local.region}:${local.account}:key/*"]
    condition {
      test     = "StringEquals"
      variable = "aws:ResourceTag/project"
      values   = [local.contract.tags.project]
    }
  }

  statement {
    sid       = "NameTheProjectsKeys"
    actions   = ["kms:CreateAlias", "kms:DeleteAlias", "kms:UpdateAlias"]
    resources = local.managed_aliases
  }
}

data "aws_iam_policy_document" "apply_nat" {
  # The NAT instance the private subnets go out through (infra/aws-base nat.tf: fck-nat's module 1.6.1, W128 L3), held to
  # what that module makes (review 2026-12-04): its Auto Scaling group by the managed names, with the calls the
  # provider makes for it (6.72.0 internal/service/autoscaling/group.go); its launch template and fixed network
  # interface, made with the project's tag and kept only while they carry it. Auto Scaling launches the instance with
  # its own role and first checks, with a RunInstances dry run as the caller, that the caller could launch from the
  # template (https://docs.aws.amazon.com/autoscaling/ec2/userguide/ec2-auto-scaling-launch-template-permissions.html):
  # so RunInstances only from a template, only from one with the project's tag, on the image fck-nat publishes and the
  # project's subnet and security group. Nothing stops or terminates an instance: the group replaces and removes its own,
  # by the instance refresh the module asks for on a change of its template (auto_rollout; the provider starts it, and
  # cancels one still running first, group.go startInstanceRefresh). 2026-12-16 the platform apply stopped on
  # StartInstanceRefresh once the NAT's template changed (W147); the module sets no other group feature (load
  # balancers, warm pool, hooks, protection, suspended processes), so these are all the calls it makes.
  statement {
    sid = "KeepTheNatGroup"
    actions = [
      "autoscaling:CancelInstanceRefresh",
      "autoscaling:CreateAutoScalingGroup",
      "autoscaling:CreateOrUpdateTags",
      "autoscaling:DeleteAutoScalingGroup",
      "autoscaling:DeleteTags",
      "autoscaling:DisableMetricsCollection",
      "autoscaling:EnableMetricsCollection",
      "autoscaling:StartInstanceRefresh",
      "autoscaling:UpdateAutoScalingGroup",
    ]
    resources = local.managed_autoscaling_groups
  }
  statement {
    sid       = "MakeTheNatPartsWithTheProjectsTag"
    actions   = ["ec2:CreateLaunchTemplate", "ec2:CreateNetworkInterface"]
    resources = ["arn:aws:ec2:${local.region}:${local.account}:launch-template/*", "arn:aws:ec2:${local.region}:${local.account}:network-interface/*"]
    condition {
      test     = "StringEquals"
      variable = "aws:RequestTag/project"
      values   = [local.contract.tags.project]
    }
  }
  statement {
    sid = "KeepTheProjectsNatParts"
    actions = [
      "ec2:CreateLaunchTemplateVersion",
      "ec2:CreateNetworkInterface",
      "ec2:DeleteLaunchTemplate",
      "ec2:DeleteLaunchTemplateVersions",
      "ec2:DeleteNetworkInterface",
      "ec2:ModifyLaunchTemplate",
      "ec2:ModifyNetworkInterfaceAttribute",
    ]
    # The interface's subnet and security group are the project's too (CreateNetworkInterface and a change of groups
    # are authorized on them as well).
    resources = [for kind in ["launch-template", "network-interface", "subnet", "security-group"] : "arn:aws:ec2:${local.region}:${local.account}:${kind}/*"]
    condition {
      test     = "StringEquals"
      variable = "aws:ResourceTag/project"
      values   = [local.contract.tags.project]
    }
  }
  # A new zone replaces the NAT's interface, and the provider frees it from the running instance first (the instance
  # refresh then starts one on the new interface): both carry the project's tag. 2026-12-16 every platform apply stopped
  # on DetachNetworkInterface after the NAT moved zones (W147).
  statement {
    sid       = "FreeTheProjectsNatInterface"
    actions   = ["ec2:DetachNetworkInterface"]
    resources = [for kind in ["instance", "network-interface"] : "arn:aws:ec2:${local.region}:${local.account}:${kind}/*"]
    condition {
      test     = "StringEquals"
      variable = "aws:ResourceTag/project"
      values   = [local.contract.tags.project]
    }
  }
  statement {
    sid       = "LaunchOnlyFromTheProjectsTemplates"
    actions   = ["ec2:RunInstances"]
    resources = ["arn:aws:ec2:${local.region}:${local.account}:launch-template/*"]
    condition {
      test     = "StringEquals"
      variable = "aws:ResourceTag/project"
      values   = [local.contract.tags.project]
    }
  }
  statement {
    sid       = "LaunchWhatTheTemplateMakes"
    actions   = ["ec2:RunInstances"]
    resources = [for kind in ["instance", "volume", "network-interface"] : "arn:aws:ec2:${local.region}:${local.account}:${kind}/*"]
    condition {
      test     = "ArnLike"
      variable = "ec2:LaunchTemplate"
      values   = ["arn:aws:ec2:${local.region}:${local.account}:launch-template/*"]
    }
  }
  statement {
    sid       = "LaunchIntoTheProjectsSubnetAndGroup"
    actions   = ["ec2:RunInstances"]
    resources = [for kind in ["subnet", "security-group"] : "arn:aws:ec2:${local.region}:${local.account}:${kind}/*"]
    condition {
      test     = "ArnLike"
      variable = "ec2:LaunchTemplate"
      values   = ["arn:aws:ec2:${local.region}:${local.account}:launch-template/*"]
    }
    condition {
      test     = "StringEquals"
      variable = "aws:ResourceTag/project"
      values   = [local.contract.tags.project]
    }
  }
  # fck-nat's own images: module 1.6.1 looks its AMI up by this owner (ec2.tf data.aws_ami owners).
  statement {
    sid       = "LaunchFckNatsImage"
    actions   = ["ec2:RunInstances"]
    resources = ["arn:aws:ec2:${local.region}::image/*"]
    condition {
      test     = "ArnLike"
      variable = "ec2:LaunchTemplate"
      values   = ["arn:aws:ec2:${local.region}:${local.account}:launch-template/*"]
    }
    condition {
      test     = "StringEquals"
      variable = "ec2:Owner"
      values   = [local.fck_nat_image_owner]
    }
  }
}

# IAM: the roles and policies the stacks make, only under the boundary and the managed names.
data "aws_iam_policy_document" "apply_identity" {
  # IAM: a role is made only with the boundary on it, and its policies change only while it carries the boundary.
  statement {
    sid       = "MakeRolesOnlyUnderTheBoundary"
    actions   = ["iam:AttachRolePolicy", "iam:CreateRole", "iam:DeleteRolePolicy", "iam:DetachRolePolicy", "iam:PutRolePermissionsBoundary", "iam:PutRolePolicy"]
    resources = local.managed_roles
    condition {
      test     = "StringEquals"
      variable = "iam:PermissionsBoundary"
      values   = [local.workload_boundary]
    }
  }

  # The role changes IAM's condition key does not cover, held to the managed names. Who may assume a role is
  # not among them: a role's trust changes only with the SSO profile (NeverATrustOrAnAssume below).
  statement {
    sid       = "ChangeTheManagedRoles"
    actions   = ["iam:DeleteRole", "iam:TagRole", "iam:UntagRole", "iam:UpdateRole", "iam:UpdateRoleDescription"]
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
      values   = ["backup.amazonaws.com", "chatbot.amazonaws.com", "ec2.amazonaws.com", "ecs-tasks.amazonaws.com", "events.amazonaws.com", "lambda.amazonaws.com", "apigateway.amazonaws.com", "restore-testing.backup.amazonaws.com", "scheduler.amazonaws.com", "ses.amazonaws.com", "states.amazonaws.com"]
    }
  }
  # An instance takes its role through an instance profile of the same managed names (the NAT instance's).
  statement {
    sid       = "KeepTheManagedInstanceProfiles"
    actions   = ["iam:AddRoleToInstanceProfile", "iam:CreateInstanceProfile", "iam:DeleteInstanceProfile", "iam:RemoveRoleFromInstanceProfile", "iam:TagInstanceProfile", "iam:UntagInstanceProfile"]
    resources = local.managed_instance_profiles
  }

  # RDS Enhanced Monitoring's roles, by name: an RDS instance is given its monitoring role (monitoring_role_arn), and
  # AWS documents no iam:PassedToService value for that hand-over (IAM user guide, passing a role, example 2), so the
  # grant names the roles instead; each trusts monitoring.rds.amazonaws.com only (the stacks' rds_monitoring).
  statement {
    sid       = "HandRdsItsMonitoringRoles"
    actions   = ["iam:PassRole"]
    resources = local.rds_monitoring_roles
  }

  statement {
    sid       = "LetTheServicesMakeTheirOwnRoles"
    actions   = ["iam:CreateServiceLinkedRole"]
    resources = ["*"]
    condition {
      test     = "StringEquals"
      variable = "iam:AWSServiceName"
      values   = ["access-analyzer.amazonaws.com", "autoscaling.amazonaws.com", "backup.amazonaws.com", "compute-optimizer.amazonaws.com", "ecs.amazonaws.com", "ecs.application-autoscaling.amazonaws.com", "rds.amazonaws.com", "management.chatbot.amazonaws.com", "restore-testing.backup.amazonaws.com"]
    }
  }
}

# What the apply role may never do beyond the ceiling's denies (infra/aws-ci-root boundaries.tf, which every CI role
# carries and no merged change can lift: the fixed layer, the CI's roles and policies, users and keys, trusts, the
# organization, the state bucket's settings, sharing, public secret policies, a key's lockout check, workload data).
data "aws_iam_policy_document" "apply_guards" {
  # A role's trust is set when it is made (each trusts one AWS service; orchestration/tests/test_aws_ci_identity.py
  # holds that in the pull request) and changed only with the SSO profile; the apply role takes on no role.
  statement {
    sid       = "NeverATrustOrAnAssume"
    effect    = "Deny"
    actions   = ["iam:UpdateAssumeRolePolicy", "sts:AssumeRole", "sts:AssumeRoleWithWebIdentity"]
    resources = ["*"]
  }
}
