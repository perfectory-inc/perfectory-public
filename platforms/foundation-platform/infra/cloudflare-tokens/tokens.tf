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

# Permission groups by name, an id each (the API's names; a name matched twice or never fails the plan, fail closed).
data "cloudflare_account_api_token_permission_groups_list" "all" {
  account_id = local.edge.account_id
}

locals {
  group_ids   = { for group in data.cloudflare_account_api_token_permission_groups_list.all.result : group.name => group.id... }
  group_names = { for group in data.cloudflare_account_api_token_permission_groups_list.all.result : group.id => group.name }
  zone        = { for name, id in local.edge.zones : name => "com.cloudflare.api.account.zone.${id}" }
}

# Listing photos purged from the cache the moment a listing closes or is erased (photos.tf's variants of each photo):
# purge only, perfectory.io only.
resource "cloudflare_account_token" "photo_purge" {
  account_id = local.edge.account_id
  name       = "perfectory-photo-purge"
  policies = [{
    effect            = "allow"
    permission_groups = [{ id = one(local.group_ids["Cache Purge"]) }]
    resources         = jsonencode({ (local.zone["perfectory.io"]) = "*" })
  }]
}

resource "aws_secretsmanager_secret" "photo_purge" {
  name        = local.tokens.photo_purge_secret
  description = "The Cloudflare token that purges listing photos from perfectory.io's cache; made by infra/cloudflare-tokens."
}

resource "aws_secretsmanager_secret_version" "photo_purge" {
  secret_id     = aws_secretsmanager_secret.photo_purge.id
  secret_string = cloudflare_account_token.photo_purge.value
}

# shortcut: people only until the purge's runtime role exists; its reader joins here with it.
resource "aws_secretsmanager_secret_policy" "photo_purge" {
  secret_arn          = aws_secretsmanager_secret.photo_purge.arn
  policy              = data.aws_iam_policy_document.only_people_read.json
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
