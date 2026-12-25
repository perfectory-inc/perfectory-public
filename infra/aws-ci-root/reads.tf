# What a plan reads (contract ci.read_only; coordinator 2026-12-09, W133): AWS's ReadOnlyAccess,
# so a new resource type never breaks every plan for want of a hand-listed read, and this layer's floor under it. The
# floor refuses every call that returns a workload's data (ci.read_only.data_reads: every action ReadOnlyAccess grants,
# its wildcards expanded through AWS's service reference, that can, an earlier version of an object among them) and
# every object and parameter read but the two a refresh makes, each returning what the states hold: the states'
# current objects (the state bucket holds nothing else), and an SSM parameter's value
# under the managed names, which the provider reads decrypted (6.72.0 internal/service/ssm/parameter.go); its decryption
# is the parameters' key's to grant through SSM, never IAM. Cognito's
# DescribeUserPoolClient returns a client secret the Lakekeeper state holds too.
# Both are attached here, to the plan and apply roles and the IAM pipeline's, which plans this layer on main as the
# plan role does on a branch, so a branch's green plan is main's too. The IAM pipeline attaches only the CI's own policies
# (iam.tf AttachOnlyTheCisOwnPolicies) and never detaches this layer's (NeverDetachTheFixedLayersPolicies). AWS updates
# ReadOnlyAccess and the actions under its wildcards; scripts/ci/read_only_drift.py expands it again every night.

locals {
  read_only          = local.ci.read_only
  read_roles         = { plan = aws_iam_role.plan.name, apply = aws_iam_role.apply.name, iam = aws_iam_role.iam.name, base = aws_iam_role.deployer["base"].name, members = aws_iam_role.deployer["members"].name }
  managed_parameters = flatten([for name in local.ci.managed_names : ["arn:aws:ssm:${local.region}:${local.account}:parameter/${name}-*", "arn:aws:ssm:${local.region}:${local.account}:parameter/${name}/*"]])
}

data "aws_iam_policy_document" "reads" {
  statement {
    sid       = "WhatReadOnlyAccessLacks"
    actions   = local.read_only.beyond
    resources = ["*"]
  }
  statement {
    sid       = "NoWorkloadData"
    effect    = "Deny"
    actions   = local.read_only.data_reads
    resources = ["*"]
  }
  statement {
    sid           = "OnlyTheStatesObjects"
    effect        = "Deny"
    actions       = local.read_only.objects
    not_resources = ["${local.state_bucket}/*"]
  }
  statement {
    sid           = "OnlyTheStacksParameters"
    effect        = "Deny"
    actions       = local.read_only.parameters
    not_resources = local.managed_parameters
  }
}

resource "aws_iam_policy" "reads" {
  name        = "${trim(local.ci.root.path, "/")}-reads"
  path        = local.ci.root.path
  description = "What the plan and apply roles read beside ReadOnlyAccess, and never read under it: a workload's data (root ADR-0627 §3)."
  policy      = data.aws_iam_policy_document.reads.json
}

resource "aws_iam_role_policy_attachment" "reads" {
  for_each = merge(
    { for role, name in local.read_roles : "${role}-read-only" => { role = name, policy = local.read_only.policy } },
    { for role, name in local.read_roles : "${role}-reads" => { role = name, policy = aws_iam_policy.reads.arn } },
  )
  role       = each.value.role
  policy_arn = each.value.policy
}
