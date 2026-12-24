# The deploy roles beside perfectory-ci-apply (contract ci.deployers): base applies what every stack stands on (the
# network, the databases, the backups, the alarm channel), members the services that hold the members (Zitadel, the
# member and staff APIs). Each is assumed by its own environment on main and only by the workflow files that apply, and each
# carries a guard of this layer, as the CI roles carry the AI node's: the resources of another deployer, which its stack
# marks with the tag, and the roles under another deployer's paths are read, never changed, used or handed on.
# A stack that takes a resource over (import) marks it, so the guards close on a resource the moment its stack holds it.
# What each role may do is infra/aws-ci's, as for every CI role; what none may do to another's is here.

locals {
  deployers = local.ci.deployers.roles
  # Every role a deployer's stack makes, by the paths the contract gives it (IAM's * spans a path's slashes). All under
  # a managed name, so the ceiling lets them be made (IamWritesOnlyOnTheManagedNames).
  deployer_roles = { for name, deployer in local.deployers : name => [for path in deployer.role_paths : "arn:aws:iam::${local.account}:role${path}*"] }
  deployer_tag   = "aws:ResourceTag/${local.ci.deployers.tag}"
  # The CI roles the guards are for: each deployer's others.
  deployer_others = merge(
    { for name in keys(local.deployers) : name => [for other in keys(local.deployers) : other if other != name] },
    { apply = keys(local.deployers) },
  )
  # What stays open on another deployer's resource: reading its description (a plan refreshes a resource its stack is
  # letting go), and what stands on a shared one: a listener's rule, a name in the namespace, a group in the network, a
  # message to the alarm topic.
  deployer_reads = [
    "application-autoscaling:Describe*",
    "application-autoscaling:List*",
    "autoscaling:Describe*",
    "backup:Describe*",
    "backup:Get*",
    "backup:List*",
    "cloudwatch:Describe*",
    "cloudwatch:Get*",
    "cloudwatch:List*",
    "cognito-idp:Describe*",
    "cognito-idp:Get*",
    "cognito-idp:List*",
    "ec2:CreateSecurityGroup",
    "ec2:Describe*",
    "ec2:Get*",
    "ecr:Describe*",
    "ecr:Get*",
    "ecr:List*",
    "ecs:Describe*",
    "ecs:List*",
    "elasticloadbalancing:*Rule",
    "elasticloadbalancing:Describe*",
    "elasticloadbalancing:SetRulePriorities",
    "events:Describe*",
    "events:List*",
    "iam:Get*",
    "iam:List*",
    "kms:Describe*",
    "kms:Get*",
    "kms:List*",
    "lambda:Get*",
    "lambda:List*",
    "logs:Describe*",
    "logs:Get*",
    "logs:List*",
    "rds:Describe*",
    "rds:List*",
    "route53:Get*",
    "route53:List*",
    "s3:Get*",
    "s3:List*",
    "scheduler:Get*",
    "scheduler:List*",
    "secretsmanager:Describe*",
    "secretsmanager:GetResourcePolicy",
    "secretsmanager:List*",
    "servicediscovery:CreateService",
    "servicediscovery:Get*",
    "servicediscovery:List*",
    "sns:Get*",
    "sns:List*",
    "sns:Publish",
    "sqs:Get*",
    "sqs:List*",
    "ssm:Describe*",
    "ssm:Get*",
    "ssm:List*",
    "states:Describe*",
    "states:List*",
    "wafv2:Describe*",
    "wafv2:Get*",
    "wafv2:List*",
  ]
}

data "aws_iam_policy_document" "deployer_trust" {
  for_each = local.deployers
  statement {
    actions = ["sts:AssumeRoleWithWebIdentity"]
    principals {
      type        = "Federated"
      identifiers = [aws_iam_openid_connect_provider.github.arn]
    }
    condition {
      test     = "StringEquals"
      variable = "${local.ci.oidc.issuer}:aud"
      values   = [local.ci.oidc.audience]
    }
    condition {
      test     = "StringEquals"
      variable = "${local.ci.oidc.issuer}:sub"
      values   = ["${local.subject}:environment:${each.value.environment}"]
    }
    # The workflow files the job may be defined in, on main.
    condition {
      test     = "StringEquals"
      variable = "${local.ci.oidc.issuer}:job_workflow_ref"
      values   = [for workflow in local.ci.deployers.workflows : "${local.repository.full_name}/${workflow}@refs/heads/main"]
    }
  }
}

resource "aws_iam_role" "deployer" {
  for_each             = local.deployers
  name                 = each.value.role
  path                 = local.ci.path
  description          = "Assumed by main's environment ${each.value.environment} of ${local.repository.full_name}: applies the ${each.key} stack."
  assume_role_policy   = data.aws_iam_policy_document.deployer_trust[each.key].json
  max_session_duration = each.value.session_minutes * 60
  permissions_boundary = aws_iam_policy.ceiling.arn
}

data "aws_iam_policy_document" "deployer_guard" {
  for_each = local.deployer_others
  statement {
    sid         = "AnotherDeployersResourcesAreReadOnly"
    effect      = "Deny"
    not_actions = local.deployer_reads
    resources   = ["*"]
    condition {
      test     = "StringEquals"
      variable = local.deployer_tag
      values   = each.value
    }
  }
  statement {
    sid         = "AnotherDeployersRolesAreReadOnly"
    effect      = "Deny"
    not_actions = ["iam:Get*", "iam:List*", "iam:Simulate*"]
    resources   = flatten([for other in each.value : local.deployer_roles[other]])
  }
  # A database is made or restored by the base stack alone: a restored copy is a new instance with no tag yet.
  dynamic "statement" {
    for_each = each.key == "base" ? [] : [true]
    content {
      sid       = "OnlyTheBaseMakesADatabase"
      effect    = "Deny"
      actions   = ["backup:StartRestoreJob", "rds:CreateDBCluster", "rds:CreateDBInstance*", "rds:Restore*", "rds:StartExportTask"]
      resources = ["*"]
    }
  }
}

resource "aws_iam_policy" "deployer_guard" {
  for_each    = local.deployer_others
  name        = "${trim(local.ci.root.path, "/")}-${each.key}-guard"
  path        = local.ci.root.path
  description = "What the ${each.key} deploy role may not do to another deployer's resources and roles."
  policy      = data.aws_iam_policy_document.deployer_guard[each.key].json
}

resource "aws_iam_role_policy_attachment" "deployer_guard" {
  for_each   = { apply = aws_iam_role.apply.name, base = aws_iam_role.deployer["base"].name, members = aws_iam_role.deployer["members"].name }
  role       = each.value
  policy_arn = aws_iam_policy.deployer_guard[each.key].arn
}

output "deployer_role_arns" {
  value = { for name, role in aws_iam_role.deployer : name => role.arn }
}
