# The token maker's secret, made once in the console (coordinator 2026-12-20), and the tokens it makes. Only people
# read either secret: each one's policy refuses every other principal, fail closed (the ceiling refuses CI roles too).

import {
  to = aws_secretsmanager_secret.maker
  id = local.tokens.maker_secret_arn
}

resource "aws_secretsmanager_secret" "maker" {
  name        = regex("secret:(.+)-[A-Za-z0-9]{6}$", local.tokens.maker_secret_arn)[0]
  description = "Cloudflare's account-owned token maker (Account API Tokens Write only), read only by infra/cloudflare-tokens with SSO."
}

data "aws_iam_policy_document" "only_people_read" {
  statement {
    sid       = "OnlyPeopleRead"
    effect    = "Deny"
    actions   = ["secretsmanager:GetSecretValue"]
    resources = ["*"]
    principals {
      type        = "*"
      identifiers = ["*"]
    }
    condition {
      test     = "ArnNotLike"
      variable = "aws:PrincipalArn"
      values   = local.people
    }
  }
}

resource "aws_secretsmanager_secret_policy" "maker" {
  secret_arn          = aws_secretsmanager_secret.maker.arn
  policy              = data.aws_iam_policy_document.only_people_read.json
  block_public_policy = true
}

# Permission groups by scope and name, an id each: one name may be a group of the account and another of a zone (2026-12-20:
# Access: Apps and Policies Write is both); a name matched twice in its scope or never fails the plan, fail closed.
data "cloudflare_account_api_token_permission_groups_list" "all" {
  account_id = local.edge.account_id
}

locals {
  groups = { for scope, key in { account = "com.cloudflare.api.account", zone = "com.cloudflare.api.account.zone", bucket = "com.cloudflare.edge.r2.bucket" } : scope => {
    for group in data.cloudflare_account_api_token_permission_groups_list.all.result : group.name => group.id... if contains(group.scopes, key)
  } }
  group_names = { for group in data.cloudflare_account_api_token_permission_groups_list.all.result : group.id => group.name }
  zone        = { for name, id in local.edge.zones : name => "com.cloudflare.api.account.zone.${id}" }
}

# Listing photos purged from the cache the moment a listing closes or is erased (photos.tf's variants of each photo):
# purge only, perfectory.io only.
# The state keeps its value: the Cloudflare provider has no write-only field for it; move it to one when it has (contract secrets.in_state).
resource "cloudflare_account_token" "photo_purge" {
  account_id = local.edge.account_id
  name       = "foundation-platform-edge-cache-writer-prod"
  policies = [{
    effect            = "allow"
    permission_groups = [{ id = one(local.groups.zone["Cache Purge"]) }]
    resources         = jsonencode({ (local.zone["perfectory.io"]) = "*" })
  }]
}

# The edge stacks' apply token (GitHub environment cloudflare-prod, PERFECTORY_CI_EDGE_APPLY_TOKEN), made by hand before
# this stack and imported with the permissions it held (2026-12-20); an edit of its policies keeps its value.
# gongzzang.app's zone joined for the product's DNS record and its mail (infra/identity-edge gongzzang-edge.tf); gongzzang.com's
# joins it the day that zone's id is one of the contract's zones (gongzzang_app.mail.zone, launch day).
import {
  to = cloudflare_account_token.edge_apply
  id = "${local.edge.account_id}/6651819ab7ae590bf365b00c59f08fbd"
}

# The state keeps its value: the Cloudflare provider has no write-only field for it; move it to one when it has (contract secrets.in_state).
resource "cloudflare_account_token" "edge_apply" {
  account_id = local.edge.account_id
  name       = "perfectory-ci-edge-apply"
  policies = [
    {
      effect            = "allow"
      permission_groups = [for name in ["Zone WAF Write", "Zone Settings Write", "Zone Read", "Workers Routes Write", "DNS Write"] : { id = one(local.groups.zone[name]) }]
      resources         = jsonencode({ (local.zone["perfectory.io"]) = "*" })
    },
    {
      effect = "allow"
      permission_groups = [for name in [
        "Workers R2 Storage Write", "Cloudflare Tunnel Write", "Access: Service Tokens Write",
        "Access: Organizations, Identity Providers, and Groups Write", "Workers Scripts Write", "Workers Scripts Read",
        "Account Settings Read", "Access: Apps and Policies Write", "Email Routing Addresses Write",
      ] : { id = one(local.groups.account[name]) }]
      resources = jsonencode({ "com.cloudflare.api.account.${local.edge.account_id}" = "*" })
    },
    {
      effect            = "allow"
      permission_groups = [for name in ["Zone Read", "Zone Settings Write", "DNS Write", "Email Routing Rules Write"] : { id = one(local.groups.zone[name]) }]
      resources         = jsonencode({ for name in ["gongzzang.app", local.contract.gongzzang_app.mail.zone] : local.zone[name] => "*" if contains(keys(local.zone), name) })
    },
  ]
  # A new token is a new value the GitHub environment does not hold: the plan stops rather than replace it.
  lifecycle {
    prevent_destroy = true
  }
}

# A worker branch's plan of the edge stacks (aws-plan.yml's edge job; the repository secrets
# PERFECTORY_CI_EDGE_PLAN_TOKEN and _TOKEN_ID, which a fork's pull request never gets). The plan refreshes nothing
# (-refresh=false: drift is the daily plan's), so it reads only what the stacks' data sources read, the zones and their
# DNS records, and the edge states' objects, as the R2 key pair of the token's id and its value's SHA-256. No account
# group: Workers R2 Storage Read would read every bucket's objects.
resource "cloudflare_account_token" "edge_plan" {
  account_id = local.edge.account_id
  name       = "perfectory-ci-edge-plan"
  policies = [
    {
      effect            = "allow"
      permission_groups = [for name in ["Zone Read", "DNS Read"] : { id = one(local.groups.zone[name]) }]
      resources         = jsonencode({ for name, zone in local.zone : zone => "*" })
    },
    {
      effect            = "allow"
      permission_groups = [{ id = one(local.groups.bucket["Workers R2 Storage Bucket Item Read"]) }]
      resources         = jsonencode({ "com.cloudflare.edge.r2.bucket.${local.edge.account_id}_default_${local.edge.state_bucket}" = "*" })
    },
  ]
}

output "edge_plan_token_id" {
  value     = cloudflare_account_token.edge_plan.id
  sensitive = true
}

output "edge_plan_token" {
  value     = cloudflare_account_token.edge_plan.value
  sensitive = true
}

resource "aws_secretsmanager_secret" "photo_purge" {
  name        = local.tokens.photo_purge_secret
  description = "The Cloudflare token that purges listing photos from perfectory.io's cache; made by infra/cloudflare-tokens."
}

# Write-only: the version keeps no copy in the state (the token's own resource above does, until its provider can't).
resource "aws_secretsmanager_secret_version" "photo_purge" {
  secret_id                = aws_secretsmanager_secret.photo_purge.id
  secret_string_wo         = cloudflare_account_token.photo_purge.value
  secret_string_wo_version = 1
}

# People and the listing API's execution role, which injects it into the task that purges (infra/aws listing-api.tf).
data "aws_iam_policy_document" "photo_purge_read" {
  statement {
    sid       = "OnlyPeopleAndThePurgeRead"
    effect    = "Deny"
    actions   = ["secretsmanager:GetSecretValue"]
    resources = ["*"]
    principals {
      type        = "*"
      identifiers = ["*"]
    }
    condition {
      test     = "ArnNotLike"
      variable = "aws:PrincipalArn"
      values   = concat(local.people, ["arn:aws:iam::${local.account}:role/${local.contract.listing_api.task.execution_role}"])
    }
  }
}

resource "aws_secretsmanager_secret_policy" "photo_purge" {
  secret_arn          = aws_secretsmanager_secret.photo_purge.arn
  policy              = data.aws_iam_policy_document.photo_purge_read.json
  block_public_policy = true
}

# Every token of the account and what it may do, by permission names (no value): what the tokens not yet made here
# hold, before each is imported with exactly that.
data "cloudflare_account_tokens" "all" {
  account_id = local.edge.account_id
}

output "account_tokens" {
  value = {
    for token in data.cloudflare_account_tokens.all.result : token.name => [
      for policy in token.policies : {
        effect      = policy.effect
        permissions = [for group in policy.permission_groups : lookup(local.group_names, group.id, group.id)]
        resources   = policy.resources
      }
    ]
  }
}
