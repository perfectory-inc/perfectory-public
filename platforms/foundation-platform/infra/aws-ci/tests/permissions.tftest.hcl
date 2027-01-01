# What the CI's roles may do: the real provider plans the stack with made-up credentials and no call, so a policy is read
# as AWS would be sent it, whatever names and locals wrote it. What the layer under it refuses them is its own test's
# (infra/aws-ci-root/tests). "@" is the account.
provider "aws" {
  region                      = "ap-northeast-2"
  access_key                  = "test"
  secret_key                  = "test"
  skip_credentials_validation = true
  skip_requesting_account_id  = true
  skip_metadata_api_check     = true
}

variables {
  source_commit = "0000000000000000000000000000000000000000"
}

override_data {
  target = data.aws_kms_alias.edge_state
  values = { target_key_arn = "arn:aws:kms:made:::key/edge" }
}

run "what_the_roles_may_do" {
  command = plan

  # Whose each policy is. The plan role holds none: it reads through the fixed layer.
  assert {
    condition = jsonencode({
      for policy in concat([for key, each in aws_iam_role_policy_attachment.ci : { role = each.role, name = local.ci_attachments[key].policy }], [for each in [
        aws_iam_role_policy.audit, aws_iam_role_policy.canary, aws_iam_role_policy.check, aws_iam_role_policy.cloudflare_front_door,
        aws_iam_role_policy.cloudflare, aws_iam_role_policy.alarm, aws_iam_role_policy.images,
      ] : { role = each.role, name = "its own ${each.name}" }]) : policy.role => policy.name...
      }) == jsonencode({
      perfectory-ci-apply             = ["guards", "identity", "keys", "node", "services", "serving"]
      perfectory-ci-base              = ["guards", "identity", "images", "keys", "nat", "services", "watch"]
      perfectory-ci-audit             = ["its own audit"]
      perfectory-ci-lakekeeper-canary = ["its own canary"]
      perfectory-ci-check             = ["its own check"]
      perfectory-ci-cloudflare        = ["its own front-door", "its own edge"]
      perfectory-ci-alarm             = ["its own alarm"]
      perfectory-ci-images            = ["its own images"]
    })
    error_message = "A role holds another role's policy, or lost one."
  }

  assert {
    condition     = distinct([for each in aws_iam_policy.ci : each.path]) == tolist(["/perfectory-ci/"])
    error_message = "A policy of the CI's is where an apply may change it."
  }

  # The roles with one job, whole.
  assert {
    condition     = data.aws_kms_alias.edge_state.name == "alias/perfectory-edge-state"
    error_message = "The Cloudflare role uses another key than the one the fixed layer made for the edge stacks' states."
  }

  assert {
    condition = { for who, policy in {
      audit      = aws_iam_role_policy.audit.policy, canary = aws_iam_role_policy.canary.policy, check = aws_iam_role_policy.check.policy,
      cloudflare = aws_iam_role_policy.cloudflare.policy, alarm = aws_iam_role_policy.alarm.policy, images = aws_iam_role_policy.images.policy,
      } : who => [for each in jsondecode(replace(policy, local.account, "@")).Statement : join(" ", concat(
        [join(",", sort(flatten([each.Action]))), "on", join(",", sort(flatten([each.Resource])))],
        flatten([for test, keys in try(each.Condition, {}) : [for key, values in keys : "when ${test} ${key} ${join(",", flatten([values]))}"]]),
      ))] } == {
      # An event is added once: a second write of the same name fails.
      audit = [
        "s3:ListBucket on arn:aws:s3:::perfectory-platform-audit-@ when StringLike s3:prefix github/*",
        "s3:PutObject on arn:aws:s3:::perfectory-platform-audit-@/github/* when Null s3:if-none-match false",
      ]
      canary = [
        "secretsmanager:GetSecretValue on ${replace(local.ci.canary.secret_arn, local.account, "@")}",
        "ecr:GetAuthorizationToken on *",
        "ecr:BatchGetImage,ecr:GetDownloadUrlForLayer on arn:aws:ecr:ap-northeast-2:@:repository/perfectory-platform/code-location",
      ]
      check = [
        "states:StartExecution on arn:aws:states:ap-northeast-2:@:stateMachine:perfectory-platform-check",
        "states:DescribeExecution on arn:aws:states:ap-northeast-2:@:execution:perfectory-platform-check:*",
        "logs:GetLogEvents on arn:aws:logs:ap-northeast-2:@:log-group:/perfectory-platform/check:log-stream:*",
        "s3:ListBucket on arn:aws:s3:::perfectory-platform-load-results-@ when StringLike s3:prefix runs/*",
        "s3:GetObject on arn:aws:s3:::perfectory-platform-load-results-@/runs/*",
      ]
      # The tunnels' tokens and the slots it mints are written and never read back; the console's Access client is the one value it reads.
      cloudflare = [
        "kms:Decrypt,kms:Encrypt,kms:GenerateDataKey on arn:aws:kms:made:::key/edge",
        "lambda:InvokeFunction on arn:aws:lambda:ap-northeast-2:@:function:perfectory-platform-r2-vend:by-pnu-smoke",
        "sns:Publish on arn:aws:sns:ap-northeast-2:@:perfectory-platform-alarms",
        join(" on ", [
          join(",", [for call in ["CreateSecret", "DeleteSecret", "DescribeSecret", "GetResourcePolicy", "ListSecretVersionIds", "PutSecretValue", "TagResource", "UntagResource", "UpdateSecret", "UpdateSecretVersionStage"] : "secretsmanager:${call}"]),
          join(",", [for name in ["data-api-tunnel", "gongzzang-load-access", "gongzzang-tunnel", "identity-tunnel", "listing-api-edge", "member-api-tunnel", "staff-tunnel"] : "arn:aws:secretsmanager:ap-northeast-2:@:secret:perfectory-platform/${name}-*"]),
        ]),
        join(" on ", [
          "secretsmanager:DescribeSecret,secretsmanager:GetResourcePolicy,secretsmanager:ListSecretVersionIds,secretsmanager:PutSecretValue",
          join(",", [for name in ["api-load", "building-load", "map-edit-lane-observe", "map-edit-lane-read", "map-edit-lane-write", "map-edit-staff-write", "parcel-load", "tile-load"] :
          "arn:aws:secretsmanager:ap-northeast-2:@:secret:perfectory-platform/source/${name}-token-*"]),
        ]),
        "secretsmanager:GetSecretValue on arn:aws:secretsmanager:ap-northeast-2:@:secret:perfectory-platform/access-oidc-client-*",
        "ssm:GetParameter on arn:aws:ssm:ap-northeast-2:@:parameter/perfectory-platform/api-keys/*",
        join(" on ", [
          join(",", [for call in ["CreateEmailIdentity", "DeleteEmailIdentity", "GetEmailIdentity", "ListTagsForResource", "PutEmailIdentityDkimAttributes", "PutEmailIdentityMailFromAttributes", "TagResource", "UntagResource"] : "ses:${call}"]),
          "arn:aws:ses:ap-northeast-2:@:identity/gongzzang.app,arn:aws:ses:ap-northeast-2:@:identity/perfectory.io",
        ]),
        "access-analyzer:ValidatePolicy on *",
      ]
      alarm = [
        "sns:Publish on arn:aws:sns:ap-northeast-2:@:perfectory-platform-alarms",
        "lambda:InvokeFunction on arn:aws:lambda:ap-northeast-2:@:function:perfectory-platform-edge-probe",
        "cloudwatch:DescribeAlarms on *",
        "iam:GetPolicy,iam:GetPolicyVersion on arn:aws:iam::aws:policy/ReadOnlyAccess",
      ]
      images = [
        "ecr:GetAuthorizationToken on *",
        join(" on ", [
          join(",", [for call in ["BatchCheckLayerAvailability", "BatchGetImage", "CompleteLayerUpload", "DescribeImages", "GetDownloadUrlForLayer", "InitiateLayerUpload", "PutImage", "UploadLayerPart"] : "ecr:${call}"]),
          "arn:aws:ecr:ap-northeast-2:@:repository/perfectory-platform/*",
        ]),
        "s3:PutObject on arn:aws:s3:::perfectory-platform-web-static/_next/static/*",
      ]
    }
    error_message = "A role with one job may do more than that job, or less."
  }

  assert {
    condition     = length(setsubtract(["cloudfront:CreateDistribution", "cloudfront:CreateInvalidation", "acm:RequestCertificate"], flatten([for each in jsondecode(aws_iam_role_policy.cloudflare_front_door.policy).Statement : each.Action]))) == 0
    error_message = "The Cloudflare role lost the front doors' policy."
  }

  # The deploy roles. A service held whole is held in one Region, and only where the stacks own every resource of it.
  assert {
    condition = one([for held in [{ for role in ["apply", "base"] : role => flatten([for key, each in aws_iam_role_policy_attachment.ci :
      jsondecode(aws_iam_policy.ci[local.ci_attachments[key].policy].policy).Statement if each.role == "perfectory-ci-${role}"]) }] :
      jsonencode({ for role, policy in held : role => sort(flatten([for each in policy : [for call in flatten([each.Action]) :
      "${call} in ${try(each.Condition.StringEquals["aws:RequestedRegion"], "any Region")}" if endswith(call, ":*")]])) })]) == jsonencode({
      apply = [for service in ["apigateway", "cognito-idp", "ecs", "events", "lambda", "rds", "secretsmanager", "servicediscovery", "sns"] : "${service}:* in ap-northeast-2"]
      base  = concat(["chatbot:* in us-east-2"], [for service in ["cognito-idp", "ecs", "events", "lambda", "rds", "secretsmanager", "servicediscovery", "sns"] : "${service}:* in ap-northeast-2"])
    })
    error_message = "A deploy role is granted another service whole, or one in another Region."
  }

  # Zones of a VPC have no name to hold them by.
  assert {
    condition = one([for held in [{ for role in ["apply", "base"] : role => flatten([for key, each in aws_iam_role_policy_attachment.ci :
      jsondecode(aws_iam_policy.ci[local.ci_attachments[key].policy].policy).Statement if each.role == "perfectory-ci-${role}"]) }] :
    distinct([for each in concat(held.apply, held.base) : each.Sid if each.Effect == "Allow" && try(each.Resource == "*", false) && !can(each.Condition)])]) == tolist(["ManageThePrivateNamespaces"])
    error_message = "A deploy role is granted something on every resource with no condition."
  }

  # The stacks tag all they make, and a service takes a tag as a call of its own: one written without it fails the first apply
  # that makes a resource of it. Left out: what carries no tag (a vault's storage, an enrollment, a receipt rule).
  assert {
    condition = one([for held in [{ for role in ["apply", "base"] : role => flatten([for key, each in aws_iam_role_policy_attachment.ci :
      jsondecode(aws_iam_policy.ci[local.ci_attachments[key].policy].policy).Statement if each.role == "perfectory-ci-${role}"]) }] :
      flatten([for role, policy in held : [
        for service, calls in { for call in distinct(flatten([for each in policy : each.Action if each.Effect == "Allow"])) : split(":", call)[0] => split(":", call)[1]... } : "${role} ${service}"
        if !contains(["backup-storage", "compute-optimizer", "ses"], service) && anytrue([for call in calls : !can(regex("^(BatchGet|Describe|Get|List|Validate|View)", call))])
        && !anytrue([for call in calls : can(regex("^([*]|TagResource|AddTagsToResource|ChangeTagsForResource|CreateOrUpdateTags|CreateTags|PutBucketTagging|TagLogGroup|TagQueue|TagRole)$", call))])
    ]])]) == []
    error_message = "A deploy role writes a service and may not tag what it makes there."
  }

  # Systems Manager: the parameters and the AI node's registration. Any other call of it is a shell, or a document that runs one.
  assert {
    condition = one([for held in [{ for role in ["apply", "base"] : role => flatten([for key, each in aws_iam_role_policy_attachment.ci :
      jsondecode(aws_iam_policy.ci[local.ci_attachments[key].policy].policy).Statement if each.role == "perfectory-ci-${role}"]) }] :
      distinct(flatten([for policy in values(held) : [for each in policy : [for call in flatten([each.Action]) : call if startswith(call, "ssm:")] if each.Effect == "Allow"]]))]) == tolist([
      "ssm:RemoveTagsFromResource", "ssm:PutParameter", "ssm:DeleteParameter", "ssm:AddTagsToResource", "ssm:UpdateAssociation", "ssm:DeleteAssociation", "ssm:CreateAssociation", "ssm:DeleteActivation", "ssm:CreateActivation",
    ])
    error_message = "A deploy role is granted another call of Systems Manager."
  }

  # IAM: what it writes is under the stacks' names, but for a service's own role and the AI node's, which Systems Manager is handed.
  assert {
    condition = one([for held in [{ for role in ["apply", "base"] : role => flatten([for key, each in aws_iam_role_policy_attachment.ci :
      jsondecode(aws_iam_policy.ci[local.ci_attachments[key].policy].policy).Statement if each.role == "perfectory-ci-${role}"]) }] :
      distinct(flatten([for role, policy in held : [for each in policy : [for on in flatten([each.Resource]) : "${role}: ${join(",", flatten([each.Action]))} on ${replace(on, local.account, "@")}"
        if !can(regex("^arn:aws:iam::[0-9]+:(role|policy|instance-profile)/(perfectory-platform|perfectory-lakekeeper)([-/][*]|[*]-rds-monitoring)$", on))]
      if each.Effect == "Allow" && strcontains(jsonencode(each.Action), "iam:")]]))]) == tolist([
      "apply: iam:CreateServiceLinkedRole on *", "apply: iam:PassRole on arn:aws:iam::@:role/perfectory-ai-node/perfectory-ai-node", "base: iam:CreateServiceLinkedRole on *",
    ])
    error_message = "A deploy role writes IAM outside the stacks' names."
  }

  # Every bucket and object a deploy role is granted: its stacks' states, and the settings of the stacks' own buckets, never an
  # object of one and never the state bucket's settings. Of a member's paper and a customer's mail no version is kept.
  assert {
    condition = one([for held in [{ for role in ["apply", "base"] : role => flatten([for key, each in aws_iam_role_policy_attachment.ci :
      jsondecode(aws_iam_policy.ci[local.ci_attachments[key].policy].policy).Statement if each.role == "perfectory-ci-${role}"]) }] :
      jsonencode({ for role, policy in held : role => { for grant in flatten([for each in policy : [for on in flatten([each.Resource]) : { on = on, calls = jsonencode(each.Action) }]
        if strcontains(jsonencode(each.Action), "s3:")]) : replace(trimprefix(grant.on, "arn:aws:s3:::"), local.account, "@") =>
      strcontains(grant.calls, "Object") ? grant.calls : strcontains(grant.calls, "s3:PutBucketVersioning") ? "settings, versions" : "settings" } })]) == jsonencode({
      for role, own in {
        apply = {
          "perfectory-platform-load-results-@"       = "settings"
          "perfectory-platform-work-@"               = "settings"
          perfectory-platform-inquiries              = "settings"
          "perfectory-platform-member-papers-@"      = "settings"
          "perfectory-platform-member-keys-@"        = "settings, versions"
          "perfectory-platform-customer-photos-copy" = "settings, versions"
        }
        base = { "perfectory-platform-audit-@" = "settings, versions" }
      } : role => merge(own, { for stack in ["aws-base", "aws-platform", "lakekeeper-prod"] : "perfectory-platform-tofu-state-@/${stack}/*" => jsonencode(["s3:PutObject", "s3:DeleteObject"]) })
    })
    error_message = "A deploy role writes an object, or sets a bucket, that is not its stacks' state or bucket."
  }

  assert {
    condition     = length(distinct([for key in concat(local.ci_state_keys, [local.ci.state_key]) : split("/", key)[0]])) == length(local.ci_state_keys) + 1
    error_message = "Two stacks keep their states in one directory, which one grant opens."
  }

  # Granted nowhere, whatever the resource: a shell, a stopped instance, a key's use, a backup started, deleted or unlocked,
  # a trust, a user, a bucket opened or deleted, an image pushed; and the apply role nothing of the base's (the NAT, the
  # alarm channel, the budgets, the repositories).
  assert {
    condition = one([for held in [{ for role in ["apply", "base"] : role => flatten([for key, each in aws_iam_role_policy_attachment.ci :
      jsondecode(aws_iam_policy.ci[local.ci_attachments[key].policy].policy).Statement if each.role == "perfectory-ci-${role}"]) }] :
      flatten([for role, policy in held : [for call in concat([
        "ssm:SendCommand", "ssm:StartSession", "ssm:StartAutomationExecution", "ec2:TerminateInstances", "ec2:StopInstances", "ec2:RebootInstances", "ec2:ModifyInstanceAttribute",
        "kms:Decrypt", "kms:Encrypt", "kms:GenerateDataKey", "kms:GenerateDataKeyWithoutPlaintext", "kms:ReEncryptFrom", "kms:ReEncryptTo",
        "backup:StartCopyJob", "backup:StartBackupJob", "backup:StartRestoreJob", "backup:DeleteRecoveryPoint", "backup:DisassociateRecoveryPoint", "backup:UpdateRecoveryPointLifecycle", "backup:DeleteBackupVaultLockConfiguration",
        "iam:UpdateAssumeRolePolicy", "sts:AssumeRole", "sts:AssumeRoleWithWebIdentity", "iam:CreateUser", "iam:CreateAccessKey", "s3:PutBucketPolicy", "s3:PutBucketAcl", "s3:DeleteBucket", "ecr:PutImage", "logs:GetLogEvents",
        ], role == "base" ? [] : ["ec2:RunInstances", "ec2:CreateLaunchTemplate", "autoscaling:UpdateAutoScalingGroup", "chatbot:UpdateSlackChannelConfiguration", "budgets:ModifyBudget", "ecr:CreateRepository"]) :
        "${role} may ${call}" if anytrue([for each in policy : each.Effect == "Allow" && anytrue([for granted in flatten([each.Action]) : can(regex("^${replace(granted, "*", ".*")}$", call))])])
    ]])]) == []
    error_message = "A deploy role is granted a call none of them may make."
  }

  # The decisions, asked of the policies as AWS's evaluation would: [whose policies, the calls, the resource, the request's
  # context beside the Region, what they decide]. An explicit deny wins; a condition on a key the request lacks is false, but for Null.
  assert {
    condition = one([for held in [{ for role in ["apply", "base"] : role => flatten([for key, each in aws_iam_role_policy_attachment.ci :
      jsondecode(aws_iam_policy.ci[local.ci_attachments[key].policy].policy).Statement if each.role == "perfectory-ci-${role}"]) }] :
      [for asked in flatten([for each in [
        # An instance: only what Auto Scaling makes from a template of the project, on fck-nat's image, into the project's subnet and group.
        ["base", ["ec2:RunInstances"], "arn:aws:ec2:ap-northeast-2:@:launch-template/made", { "aws:ResourceTag/project" = "perfectory-platform" }, "allowed"],
        ["base", ["ec2:RunInstances"], "arn:aws:ec2:ap-northeast-2:@:launch-template/made", {}, "open"],
        ["base", ["ec2:RunInstances"], "arn:aws:ec2:ap-northeast-2:@:instance/made", { "ec2:LaunchTemplate" = "arn:aws:ec2:ap-northeast-2:@:launch-template/made" }, "allowed"],
        ["base", ["ec2:RunInstances"], "arn:aws:ec2:ap-northeast-2:@:instance/made", { "aws:ResourceTag/project" = "perfectory-platform" }, "open"],
        ["base", ["ec2:RunInstances"], "arn:aws:ec2:ap-northeast-2:@:subnet/made", { "ec2:LaunchTemplate" = "arn:aws:ec2:ap-northeast-2:@:launch-template/made", "aws:ResourceTag/project" = "perfectory-platform" }, "allowed"],
        ["base", ["ec2:RunInstances"], "arn:aws:ec2:ap-northeast-2:@:security-group/made", { "ec2:LaunchTemplate" = "arn:aws:ec2:ap-northeast-2:@:launch-template/made" }, "open"],
        ["base", ["ec2:RunInstances"], "arn:aws:ec2:ap-northeast-2::image/made", { "ec2:LaunchTemplate" = "arn:aws:ec2:ap-northeast-2:@:launch-template/made", "ec2:Owner" = local.fck_nat_image_owner }, "allowed"],
        ["base", ["ec2:RunInstances"], "arn:aws:ec2:ap-northeast-2::image/made", { "ec2:LaunchTemplate" = "arn:aws:ec2:ap-northeast-2:@:launch-template/made", "ec2:Owner" = "999999999999" }, "open"],
        ["base", ["autoscaling:UpdateAutoScalingGroup", "autoscaling:StartInstanceRefresh", "autoscaling:CancelInstanceRefresh"], "arn:aws:autoscaling:ap-northeast-2:@:autoScalingGroup:made:autoScalingGroupName/perfectory-platform-nat", {}, "allowed"],
        ["base", ["autoscaling:UpdateAutoScalingGroup", "autoscaling:DeleteAutoScalingGroup"], "arn:aws:autoscaling:ap-northeast-2:@:autoScalingGroup:made:autoScalingGroupName/made", {}, "open"],
        ["base", ["ec2:CreateLaunchTemplate", "ec2:CreateNetworkInterface"], "arn:aws:ec2:ap-northeast-2:@:network-interface/made", {}, "open"],
        ["base", ["ec2:CreateNetworkInterface"], "arn:aws:ec2:ap-northeast-2:@:network-interface/made", { "aws:RequestTag/project" = "perfectory-platform" }, "allowed"],
        ["base", ["ec2:DetachNetworkInterface", "ec2:DeleteNetworkInterface"], "arn:aws:ec2:ap-northeast-2:@:network-interface/made", { "aws:ResourceTag/project" = "perfectory-platform" }, "allowed"],
        ["base", ["ec2:DetachNetworkInterface", "ec2:DeleteNetworkInterface"], "arn:aws:ec2:ap-northeast-2:@:network-interface/made", {}, "open"],
        # An EC2 tag: as the resource is made, or on the project's own, so the tag the rows above rely on is the stacks' alone.
        ["apply", ["ec2:CreateTags"], "arn:aws:ec2:ap-northeast-2:@:instance/made", { "ec2:CreateAction" = "RunInstances" }, "allowed"],
        ["base", ["ec2:CreateTags"], "arn:aws:ec2:ap-northeast-2:@:instance/made", { "ec2:CreateAction" = "RunInstances" }, "allowed"],
        ["apply", ["ec2:CreateTags", "ec2:DeleteTags"], "arn:aws:ec2:ap-northeast-2:@:instance/made", { "aws:ResourceTag/project" = "perfectory-platform" }, "allowed"],
        ["base", ["ec2:CreateTags", "ec2:DeleteTags"], "arn:aws:ec2:ap-northeast-2:@:instance/made", { "aws:ResourceTag/project" = "perfectory-platform" }, "allowed"],
        ["apply", ["ec2:CreateTags", "ec2:DeleteTags"], "arn:aws:ec2:ap-northeast-2:@:instance/made", {}, "open"],
        ["base", ["ec2:CreateTags", "ec2:DeleteTags"], "arn:aws:ec2:ap-northeast-2:@:instance/made", {}, "open"],
        # The stacks' parameters and keys, by their names and the project's tag; a grant on a key goes through the three services alone.
        ["apply", ["ssm:PutParameter", "ssm:DeleteParameter"], "arn:aws:ssm:ap-northeast-2:@:parameter/perfectory-platform/made", {}, "allowed"],
        ["base", ["ssm:PutParameter", "ssm:DeleteParameter"], "arn:aws:ssm:ap-northeast-2:@:parameter/perfectory-platform/made", {}, "allowed"],
        ["apply", ["ssm:PutParameter", "ssm:DeleteParameter"], "arn:aws:ssm:ap-northeast-2:@:parameter/made", {}, "open"],
        ["base", ["ssm:PutParameter", "ssm:DeleteParameter"], "arn:aws:ssm:ap-northeast-2:@:parameter/made", {}, "open"],
        ["apply", ["kms:CreateKey"], "*", { "aws:RequestTag/project" = "perfectory-platform" }, "allowed"],
        ["base", ["kms:CreateKey"], "*", { "aws:RequestTag/project" = "perfectory-platform" }, "allowed"],
        ["apply", ["kms:CreateKey"], "*", {}, "open"],
        ["base", ["kms:CreateKey"], "*", {}, "open"],
        ["apply", ["kms:CreateKey"], "*", { "aws:RequestTag/project" = "perfectory-platform", "aws:RequestedRegion" = "us-east-1" }, "open"],
        ["base", ["kms:CreateKey"], "*", { "aws:RequestTag/project" = "perfectory-platform", "aws:RequestedRegion" = "us-east-1" }, "open"],
        ["apply", ["kms:PutKeyPolicy", "kms:ScheduleKeyDeletion"], "arn:aws:kms:ap-northeast-2:@:key/made", { "aws:ResourceTag/project" = "perfectory-platform" }, "allowed"],
        ["base", ["kms:PutKeyPolicy", "kms:ScheduleKeyDeletion"], "arn:aws:kms:ap-northeast-2:@:key/made", { "aws:ResourceTag/project" = "perfectory-platform" }, "allowed"],
        ["apply", ["kms:PutKeyPolicy", "kms:ScheduleKeyDeletion", "kms:TagResource"], "arn:aws:kms:ap-northeast-2:@:key/made", {}, "open"],
        ["base", ["kms:PutKeyPolicy", "kms:ScheduleKeyDeletion", "kms:TagResource"], "arn:aws:kms:ap-northeast-2:@:key/made", {}, "open"],
        ["apply", ["kms:CreateAlias", "kms:DeleteAlias"], "arn:aws:kms:ap-northeast-2:@:alias/perfectory-platform-made", {}, "allowed"],
        ["base", ["kms:CreateAlias", "kms:DeleteAlias"], "arn:aws:kms:ap-northeast-2:@:alias/perfectory-platform-made", {}, "allowed"],
        ["apply", ["kms:CreateAlias", "kms:DeleteAlias"], "arn:aws:kms:ap-northeast-2:@:alias/made", {}, "open"],
        ["base", ["kms:CreateAlias", "kms:DeleteAlias"], "arn:aws:kms:ap-northeast-2:@:alias/made", {}, "open"],
        ["apply", ["kms:CreateGrant"], "arn:aws:kms:ap-northeast-2:@:key/made", { "kms:ViaService" = "rds.ap-northeast-2.amazonaws.com" }, "allowed"],
        ["base", ["kms:CreateGrant"], "arn:aws:kms:ap-northeast-2:@:key/made", { "kms:ViaService" = "rds.ap-northeast-2.amazonaws.com" }, "allowed"],
        ["apply", ["kms:CreateGrant"], "arn:aws:kms:ap-northeast-2:@:key/made", { "aws:ResourceTag/project" = "perfectory-platform" }, "open"],
        ["base", ["kms:CreateGrant"], "arn:aws:kms:ap-northeast-2:@:key/made", { "aws:ResourceTag/project" = "perfectory-platform" }, "open"],
        ["apply", ["kms:CreateGrant"], "arn:aws:kms:ap-northeast-2:@:key/made", { "kms:ViaService" = "ecs.ap-northeast-2.amazonaws.com" }, "open"],
        ["base", ["kms:CreateGrant"], "arn:aws:kms:ap-northeast-2:@:key/made", { "kms:ViaService" = "ecs.ap-northeast-2.amazonaws.com" }, "open"],
        # IAM: a role under the workload boundary alone, handed to the stacks' services alone; RDS, which names no service, its monitoring roles; no trust changed, no role taken.
        ["apply", ["iam:CreateRole", "iam:PutRolePolicy", "iam:AttachRolePolicy", "iam:PutRolePermissionsBoundary"], "arn:aws:iam::@:role/perfectory-platform-made", { "iam:PermissionsBoundary" = "arn:aws:iam::@:policy/perfectory-ci/perfectory-ci-workload-boundary" }, "allowed"],
        ["base", ["iam:CreateRole", "iam:PutRolePolicy", "iam:AttachRolePolicy", "iam:PutRolePermissionsBoundary"], "arn:aws:iam::@:role/perfectory-platform-made", { "iam:PermissionsBoundary" = "arn:aws:iam::@:policy/perfectory-ci/perfectory-ci-workload-boundary" }, "allowed"],
        ["apply", ["iam:CreateRole", "iam:PutRolePolicy", "iam:AttachRolePolicy", "iam:PutRolePermissionsBoundary"], "arn:aws:iam::@:role/perfectory-platform-made", {}, "open"],
        ["base", ["iam:CreateRole", "iam:PutRolePolicy", "iam:AttachRolePolicy", "iam:PutRolePermissionsBoundary"], "arn:aws:iam::@:role/perfectory-platform-made", {}, "open"],
        ["apply", ["iam:CreateRole", "iam:PutRolePolicy"], "arn:aws:iam::@:role/perfectory-platform-made", { "iam:PermissionsBoundary" = "arn:aws:iam::@:policy/perfectory-ci-root/perfectory-ci-ceiling" }, "open"],
        ["base", ["iam:CreateRole", "iam:PutRolePolicy"], "arn:aws:iam::@:role/perfectory-platform-made", { "iam:PermissionsBoundary" = "arn:aws:iam::@:policy/perfectory-ci-root/perfectory-ci-ceiling" }, "open"],
        ["apply", ["iam:PassRole"], "arn:aws:iam::@:role/perfectory-platform-made", { "iam:PassedToService" = "ecs-tasks.amazonaws.com" }, "allowed"],
        ["base", ["iam:PassRole"], "arn:aws:iam::@:role/perfectory-platform-made", { "iam:PassedToService" = "ecs-tasks.amazonaws.com" }, "allowed"],
        ["apply", ["iam:PassRole"], "arn:aws:iam::@:role/perfectory-platform-made", { "iam:PassedToService" = "ssm.amazonaws.com" }, "open"],
        ["base", ["iam:PassRole"], "arn:aws:iam::@:role/perfectory-platform-made", { "iam:PassedToService" = "ssm.amazonaws.com" }, "open"],
        ["apply", ["iam:PassRole"], "arn:aws:iam::@:role/perfectory-platform-made", {}, "open"],
        ["base", ["iam:PassRole"], "arn:aws:iam::@:role/perfectory-platform-made", {}, "open"],
        ["apply", ["iam:PassRole"], "arn:aws:iam::@:role/perfectory-platform-made-rds-monitoring", {}, "allowed"],
        ["base", ["iam:PassRole"], "arn:aws:iam::@:role/perfectory-platform-made-rds-monitoring", {}, "allowed"],
        ["apply", ["iam:PassRole"], "arn:aws:iam::@:role/perfectory-ai-node/perfectory-ai-node", { "iam:PassedToService" = "ssm.amazonaws.com" }, "allowed"],
        ["apply", ["iam:PassRole"], "arn:aws:iam::@:role/perfectory-ai-node/perfectory-ai-node", { "iam:PassedToService" = "ecs-tasks.amazonaws.com" }, "open"],
        ["apply", ["iam:CreateServiceLinkedRole"], "*", { "iam:AWSServiceName" = "access-analyzer.amazonaws.com" }, "allowed"],
        ["base", ["iam:CreateServiceLinkedRole"], "*", { "iam:AWSServiceName" = "access-analyzer.amazonaws.com" }, "allowed"],
        ["apply", ["iam:CreateServiceLinkedRole"], "*", { "iam:AWSServiceName" = "made.amazonaws.com" }, "open"],
        ["base", ["iam:CreateServiceLinkedRole"], "*", { "iam:AWSServiceName" = "made.amazonaws.com" }, "open"],
        ["apply", ["iam:UpdateAssumeRolePolicy", "sts:AssumeRole", "sts:AssumeRoleWithWebIdentity"], "arn:aws:iam::@:role/perfectory-platform-made", {}, "denied"],
        ["base", ["iam:UpdateAssumeRolePolicy", "sts:AssumeRole", "sts:AssumeRoleWithWebIdentity"], "arn:aws:iam::@:role/perfectory-platform-made", {}, "denied"],
        # The backup vault's lock: to the contract's two numbers, and never in the mode nobody could undo.
        ["apply", ["backup:PutBackupVaultLockConfiguration"], "arn:aws:backup:ap-northeast-2:@:backup-vault:perfectory-platform", { "backup:MinRetentionDays" = "35", "backup:MaxRetentionDays" = "365" }, "allowed"],
        ["base", ["backup:PutBackupVaultLockConfiguration"], "arn:aws:backup:ap-northeast-2:@:backup-vault:perfectory-platform", { "backup:MinRetentionDays" = "35", "backup:MaxRetentionDays" = "365" }, "allowed"],
        ["apply", ["backup:PutBackupVaultLockConfiguration"], "arn:aws:backup:ap-northeast-2:@:backup-vault:perfectory-platform", { "backup:MinRetentionDays" = "1", "backup:MaxRetentionDays" = "365" }, "open"],
        ["base", ["backup:PutBackupVaultLockConfiguration"], "arn:aws:backup:ap-northeast-2:@:backup-vault:perfectory-platform", { "backup:MinRetentionDays" = "1", "backup:MaxRetentionDays" = "365" }, "open"],
        ["apply", ["backup:PutBackupVaultLockConfiguration"], "arn:aws:backup:ap-northeast-2:@:backup-vault:perfectory-platform", { "backup:MinRetentionDays" = "35", "backup:MaxRetentionDays" = "36500" }, "open"],
        ["base", ["backup:PutBackupVaultLockConfiguration"], "arn:aws:backup:ap-northeast-2:@:backup-vault:perfectory-platform", { "backup:MinRetentionDays" = "35", "backup:MaxRetentionDays" = "36500" }, "open"],
        ["apply", ["backup:PutBackupVaultLockConfiguration"], "arn:aws:backup:ap-northeast-2:@:backup-vault:perfectory-platform", { "backup:MinRetentionDays" = "35", "backup:MaxRetentionDays" = "365", "backup:ChangeableForDays" = "3" }, "open"],
        ["base", ["backup:PutBackupVaultLockConfiguration"], "arn:aws:backup:ap-northeast-2:@:backup-vault:perfectory-platform", { "backup:MinRetentionDays" = "35", "backup:MaxRetentionDays" = "365", "backup:ChangeableForDays" = "3" }, "open"],
        ["apply", ["backup:PutBackupVaultLockConfiguration"], "arn:aws:backup:ap-northeast-2:@:backup-vault:perfectory-platform-made", { "backup:MinRetentionDays" = "35", "backup:MaxRetentionDays" = "365" }, "open"],
        ["base", ["backup:PutBackupVaultLockConfiguration"], "arn:aws:backup:ap-northeast-2:@:backup-vault:perfectory-platform-made", { "backup:MinRetentionDays" = "35", "backup:MaxRetentionDays" = "365" }, "open"],
        # The AI node: its one document.
        ["apply", ["ssm:CreateAssociation", "ssm:UpdateAssociation"], "arn:aws:ssm:ap-northeast-2:@:document/perfectory-ai-node-converge", {}, "allowed"],
        ["apply", ["ssm:CreateAssociation", "ssm:UpdateAssociation"], "arn:aws:ssm:ap-northeast-2:@:document/AWS-RunShellScript", {}, "open"],
        ["apply", ["ssm:AddTagsToResource"], "arn:aws:ssm:ap-northeast-2:@:association/made", { "aws:RequestTag/project" = "perfectory-platform" }, "allowed"],
        ["apply", ["ssm:AddTagsToResource"], "arn:aws:ssm:ap-northeast-2:@:association/made", {}, "open"],
        # What tells the team, by name: the channel (its tag calls match no Region), the alarms' rules in other Regions, the budgets, the anomaly monitor, the analyzer.
        ["base", ["chatbot:UpdateSlackChannelConfiguration"], "arn:aws:chatbot::@:chat-configuration/slack-channel/perfectory-platform-alarms", { "aws:RequestedRegion" = "us-east-2" }, "allowed"],
        ["base", ["chatbot:UpdateSlackChannelConfiguration"], "arn:aws:chatbot::@:chat-configuration/slack-channel/perfectory-platform-alarms", {}, "open"],
        ["base", ["chatbot:TagResource", "chatbot:UntagResource"], "arn:aws:chatbot::@:chat-configuration/slack-channel/perfectory-platform-alarms", {}, "allowed"],
        ["base", ["chatbot:TagResource"], "arn:aws:chatbot::@:chat-configuration/slack-channel/made", {}, "open"],
        ["apply", ["events:PutRule", "events:PutTargets"], "arn:aws:events:us-east-1:@:rule/perfectory-platform-root-sign-in", { "aws:RequestedRegion" = "us-east-1" }, "allowed"],
        ["apply", ["events:PutRule", "events:PutTargets"], "arn:aws:events:us-east-2:@:rule/perfectory-platform-root-sign-in", { "aws:RequestedRegion" = "us-east-2" }, "allowed"],
        ["apply", ["events:PutRule", "events:PutTargets"], "arn:aws:events:us-west-2:@:rule/perfectory-platform-root-sign-in", { "aws:RequestedRegion" = "us-west-2" }, "allowed"],
        ["base", ["events:PutRule", "events:PutTargets"], "arn:aws:events:us-east-1:@:rule/perfectory-platform-alarms-state", { "aws:RequestedRegion" = "us-east-1" }, "allowed"],
        ["apply", ["events:PutRule"], "arn:aws:events:us-east-1:@:rule/made", { "aws:RequestedRegion" = "us-east-1" }, "open"],
        ["base", ["events:PutRule"], "arn:aws:events:us-east-1:@:rule/made", { "aws:RequestedRegion" = "us-east-1" }, "open"],
        ["base", ["budgets:ModifyBudget"], "arn:aws:budgets::@:budget/perfectory-platform-monthly", {}, "allowed"],
        ["base", ["budgets:ModifyBudget"], "arn:aws:budgets::@:budget/perfectory-check-runner", {}, "allowed"],
        ["base", ["budgets:ModifyBudget"], "arn:aws:budgets::@:budget/made", {}, "open"],
        ["base", ["ce:CreateAnomalyMonitor"], "arn:aws:ce::@:anomalymonitor/made", {}, "allowed"],
        ["base", ["ce:CreateAnomalySubscription"], "arn:aws:ce::@:anomalysubscription/made", {}, "allowed"],
        ["base", ["access-analyzer:CreateAnalyzer"], "arn:aws:access-analyzer:ap-northeast-2:@:analyzer/perfectory-platform-made", {}, "allowed"],
        ["base", ["access-analyzer:CreateAnalyzer"], "arn:aws:access-analyzer:ap-northeast-2:@:analyzer/made", {}, "open"],
        # The queues, the schedules, the state machines and the image repositories, by name.
        ["apply", ["sqs:CreateQueue"], "arn:aws:sqs:ap-northeast-2:@:perfectory-platform-made", {}, "allowed"],
        ["base", ["sqs:CreateQueue"], "arn:aws:sqs:ap-northeast-2:@:perfectory-platform-made", {}, "allowed"],
        ["apply", ["sqs:CreateQueue"], "arn:aws:sqs:ap-northeast-2:@:made", {}, "open"],
        ["base", ["sqs:CreateQueue"], "arn:aws:sqs:ap-northeast-2:@:made", {}, "open"],
        ["apply", ["scheduler:CreateSchedule"], "arn:aws:scheduler:ap-northeast-2:@:schedule/default/perfectory-platform-made", {}, "allowed"],
        ["base", ["scheduler:CreateSchedule"], "arn:aws:scheduler:ap-northeast-2:@:schedule/default/perfectory-platform-made", {}, "allowed"],
        ["apply", ["scheduler:CreateSchedule"], "arn:aws:scheduler:ap-northeast-2:@:schedule/default/made", {}, "open"],
        ["base", ["scheduler:CreateSchedule"], "arn:aws:scheduler:ap-northeast-2:@:schedule/default/made", {}, "open"],
        ["apply", ["states:UpdateStateMachine"], "arn:aws:states:ap-northeast-2:@:stateMachine:perfectory-platform-made", {}, "allowed"],
        ["base", ["states:UpdateStateMachine"], "arn:aws:states:ap-northeast-2:@:stateMachine:perfectory-platform-made", {}, "allowed"],
        ["apply", ["states:UpdateStateMachine"], "arn:aws:states:ap-northeast-2:@:stateMachine:made", {}, "open"],
        ["base", ["states:UpdateStateMachine"], "arn:aws:states:ap-northeast-2:@:stateMachine:made", {}, "open"],
        ["base", ["ecr:CreateRepository", "ecr:PutLifecyclePolicy"], "arn:aws:ecr:ap-northeast-2:@:repository/perfectory-platform/made", {}, "allowed"],
        ["base", ["ecr:CreateRepository"], "arn:aws:ecr:ap-northeast-2:@:repository/made", {}, "open"],
        ] : [for call in each[1] : { who = each[0], call = call, on = replace(each[2], "@", local.account), with = { for key, value in merge({ "aws:RequestedRegion" = "ap-northeast-2" }, each[3]) : key => replace(value, "@", local.account) }, said = each[4] }]]) :
        "${asked.who}: ${asked.call} on ${asked.on} with ${jsonencode(asked.with)} is not ${asked.said}" if asked.said != one([for effects in [[
          for statement in held[asked.who] : statement.Effect
          if anytrue([for each in flatten([statement.Action]) : can(regex("^${replace(each, "*", ".*")}$", asked.call))])
          && anytrue([for each in flatten([statement.Resource]) : can(regex("^${replace(each, "*", ".*")}$", asked.on))])
          && alltrue(flatten([for test, keys in try(statement.Condition, {}) : [for key, values in keys :
            test == "Null" ? values == tostring(!can(asked.with[key])) :
            can(asked.with[key]) && anytrue([for each in flatten([values]) : test == "ArnLike" ? can(regex("^${replace(each, "*", ".*")}$", asked.with[key])) : each == asked.with[key]])
          ]]))
        ]] : contains(effects, "Deny") ? "denied" : contains(effects, "Allow") ? "allowed" : "open"])
    ]]) == []
    error_message = "The policies decide otherwise."
  }
}
