# What a plan reads (root ADR-0627 §3): the state of every stack, without writing its lock (a pull request
# plans with -lock=false), and the configuration of what the stacks manage, by each service's describe and
# list calls. No call that returns a workload's data is here: no secret value (every secret version of the
# stacks is write-only, which the provider reads by ListSecretVersionIds alone), no log event, no object but
# the states, no function invocation, no shell in a task. Two reads do return a secret, and each only one the
# states already hold: Cognito's DescribeUserPoolClient returns the client's secret, which the Lakekeeper stack's
# state holds too (root ADR-0619's 2026-11-27 note); and the refresh of an SSM parameter reads its value
# decrypted (provider 6.72.0 internal/service/ssm/parameter.go, read: findParameterByName(..., true)), which is
# the parameter's value in the state. So GetParameter is granted under the managed names alone
# (ReadTheStacksParameters), and its decryption is the parameters' key's to grant through SSM (root ADR-0627's
# 2026-12-04 note); no IAM statement here gives kms:Decrypt.

data "aws_iam_policy_document" "plan" {
  # The audit bucket too: the provider finds a bucket by HeadBucket, which S3 grants only to s3:ListBucket on the bucket
  # (S3 API Reference, HeadBucket); without it a refresh reads the bucket as gone and an apply creates it again, which
  # S3 refuses (409 BucketAlreadyOwnedByYou, 2026-12-09). Its keys are the GitHub events' names, which this public
  # repository's pull requests and runs already show.
  statement {
    sid       = "ReadTheStates"
    actions   = ["s3:ListBucket"]
    resources = [local.state_bucket, local.audit_bucket]
  }
  # Each stack's own state key and its lock (the CI identity's two layers included), nothing else in the bucket.
  statement {
    sid       = "ReadTheStateObjects"
    actions   = ["s3:GetObject"]
    resources = [for key in concat(local.ci_state_keys, [local.ci.state_key, local.ci.root.state_key]) : "${local.state_bucket}/${key}*"]
  }
  statement {
    sid       = "ReadTheStateBucket"
    actions   = ["s3:GetBucket*", "s3:Get*Configuration"]
    resources = [local.state_bucket, local.audit_bucket]
  }
  # The account-wide reads a refresh makes. Each is configuration, which the code in this public repository
  # already shows; Resource "*" because these calls take no resource or list across one.
  statement {
    sid = "ReadWhatTheStacksManage"
    actions = [
      "autoscaling:Describe*",
      "backup:Describe*",
      "backup:Get*",
      "backup:List*",
      "budgets:ListTagsForResource",
      "budgets:ViewBudget",
      "chatbot:Describe*",
      "chatbot:Get*",
      "chatbot:List*",
      "cloudwatch:DescribeAlarms",
      "cloudwatch:ListTagsForResource",
      "cognito-idp:Describe*",
      "cognito-idp:GetUserPoolMfaConfig",
      "cognito-idp:List*",
      "ec2:Describe*",
      "ecs:Describe*",
      "ecs:List*",
      "events:DescribeRule",
      "events:ListTagsForResource",
      "events:ListTargetsByRule",
      "iam:Get*",
      "iam:List*",
      "kms:DescribeKey",
      "kms:GetKeyPolicy",
      "kms:GetKeyRotationStatus",
      "kms:ListAliases",
      "kms:ListResourceTags",
      "lambda:Get*",
      "lambda:List*",
      "logs:Describe*",
      "logs:ListTagsForResource",
      "logs:ListTagsLogGroup",
      "rds:Describe*",
      "rds:ListTagsForResource",
      "route53:Get*",
      "route53:List*",
      "secretsmanager:DescribeSecret",
      "secretsmanager:GetRandomPassword",
      "secretsmanager:GetResourcePolicy",
      "secretsmanager:ListSecretVersionIds",
      "secretsmanager:ListSecrets",
      "servicediscovery:Get*",
      "servicediscovery:List*",
      "sns:GetDataProtectionPolicy",
      "sns:GetSubscriptionAttributes",
      "sns:GetTopicAttributes",
      "sns:ListSubscriptionsByTopic",
      "sns:ListTagsForResource",
      "sns:ListTopics",
      "ssm:DescribeActivations",
      "ssm:DescribeAssociation",
      "ssm:DescribeDocument",
      # The AI node's document (infra/aws-ci-root/ai-node.tf): a refresh reads its content, sharing and tags too.
      "ssm:DescribeDocumentPermission",
      "ssm:DescribeParameters",
      "ssm:GetDocument",
      "ssm:ListTagsForResource",
    ]
    resources = ["*"]
  }
  # The stacks' SSM parameters, under the managed names only (the header: a refresh reads the value).
  statement {
    sid       = "ReadTheStacksParameters"
    actions   = ["ssm:GetParameter", "ssm:ListTagsForResource"]
    resources = local.managed_parameters
  }
  # The AI node's association's tags (infra/aws ai-node.tf).
  statement {
    sid       = "ReadTheAiNodesAssociationTags"
    actions   = ["ssm:ListTagsForResource"]
    resources = ["arn:aws:ssm:${local.region}:${local.account}:association/*"]
  }
  # IAM's validation of the policy documents a plan renders (scripts/deploy/aws-stack.py invalid, W131): it takes
  # the document alone and reads nothing of the account, so no resource can be named; access level Read.
  statement {
    sid       = "ValidateThePlansPolicies"
    actions   = ["access-analyzer:ValidatePolicy"]
    resources = ["*"]
  }
}
