# What a plan reads (root ADR-0627 §3): the state of every stack, without writing its lock (a pull request
# plans with -lock=false), and the configuration of what the stacks manage, by each service's describe and
# list calls. No call that returns a workload's data is here: no secret value (every secret version of the
# stacks is write-only, which the provider reads by ListSecretVersionIds alone), no log event, no object but
# the states, no function invocation, no shell in a task. One value a plan does read is a secret: Cognito's
# DescribeUserPoolClient returns the client's secret, which the Lakekeeper stack's state holds too (root
# ADR-0619's 2026-11-27 note); the plan role reaches no more than the states already hold.

data "aws_iam_policy_document" "plan" {
  statement {
    sid       = "ReadTheStates"
    actions   = ["s3:ListBucket"]
    resources = [local.state_bucket]
  }
  # Each stack's own state key and its lock, nothing else in the bucket.
  statement {
    sid       = "ReadTheStateObjects"
    actions   = ["s3:GetObject"]
    resources = [for key in concat(local.ci_state_keys, [local.ci.state_key]) : "${local.state_bucket}/${key}*"]
  }
  statement {
    sid       = "ReadTheStateBucket"
    actions   = ["s3:GetBucket*", "s3:Get*Configuration"]
    resources = [local.state_bucket]
  }
  # The account-wide reads a refresh makes. Each is configuration, which the code in this public repository
  # already shows; Resource "*" because these calls take no resource or list across one.
  statement {
    sid = "ReadWhatTheStacksManage"
    actions = [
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
    ]
    resources = ["*"]
  }
}
