# The account's tokens made by hand before this stack (dashboard, 2026-12-20: GET /accounts/{id}/tokens without values),
# imported with exactly what each held: an edit of a token's policies keeps its value, so whoever holds one keeps it.
# Each permission group by its id (the API's name beside it, which the API calls cosmetic). Not here: the token maker
# (it would edit itself).
locals {
  imported = {
    "AGENCY-PUBLIC-ASSETS" = {
      id       = "f3ebb6984afaa001d989f6e44ca3a71a"
      policies = [
        {
          effect = "allow"
          groups = [
            ["2efd5506f9c8494dacb1fa10a3e7d5b6", "Workers R2 Storage Bucket Item Write"],
          ]
          resources = jsonencode({ "com.cloudflare.edge.r2.bucket.${local.edge.account_id}_default_agency-public-assets" = "*" })
        },
      ]
    }
    "foundation-platform-lakehouse-catalog-reader-prod" = {
      id       = "88ea4d13f029fd289af5b84c61807d82"
      policies = [
        {
          effect = "allow"
          groups = [
            ["45db74139a62490b9b60eb7c4f34994b", "Workers R2 Data Catalog Read"],
          ]
          resources = jsonencode({ "com.cloudflare.api.account.${local.edge.account_id}" = "*" })
        },
      ]
    }
    "foundation-platform-lakehouse-catalog-writer-prod" = {
      id       = "383e793ff3bf78142c65a4720abfe5ef"
      policies = [
        {
          effect = "allow"
          groups = [
            ["f45430d92e2b4a6cb9f94f2594c141b8", "Workers R2 SQL Read"],
            ["d229766a2f7f4d299f20eaa8c9b1fde9", "Workers R2 Data Catalog Write"],
            ["bf7481a1826f439697cb59a20b22293e", "Workers R2 Storage Write"],
          ]
          resources = jsonencode({ "com.cloudflare.api.account.${local.edge.account_id}" = "*" })
        },
      ]
    }
    "foundation-platform-lakehouse-reader-prod" = {
      id       = "d22239e17bdf57357138809d3ea05787"
      policies = [
        {
          effect = "allow"
          groups = [
            ["6a018a9f2fc74eb6b293b0c548f38b39", "Workers R2 Storage Bucket Item Read"],
          ]
          resources = jsonencode({ "com.cloudflare.edge.r2.bucket.${local.edge.account_id}_default_foundation-platform-lakehouse-prod" = "*" })
        },
      ]
    }
    "foundation-platform-postgres-recovery-reader-prod" = {
      id       = "84f242a43c5503073cd9cb63e1f81669"
      policies = [
        {
          effect = "allow"
          groups = [
            ["6a018a9f2fc74eb6b293b0c548f38b39", "Workers R2 Storage Bucket Item Read"],
          ]
          resources = jsonencode({ "com.cloudflare.edge.r2.bucket.${local.edge.account_id}_default_foundation-platform-postgres-recovery-prod" = "*" })
        },
      ]
    }
    "foundation-platform-postgres-recovery-writer-prod" = {
      id       = "337e550e829561626bf3e9e6867def7b"
      policies = [
        {
          effect = "allow"
          groups = [
            ["2efd5506f9c8494dacb1fa10a3e7d5b6", "Workers R2 Storage Bucket Item Write"],
          ]
          resources = jsonencode({ "com.cloudflare.edge.r2.bucket.${local.edge.account_id}_default_foundation-platform-postgres-recovery-prod" = "*" })
        },
      ]
    }
    "foundation-platform-tile-derivatives-reader-prod" = {
      id       = "998b5d761c393ddbf9a556ff2f7735c4"
      policies = [
        {
          effect = "allow"
          groups = [
            ["6a018a9f2fc74eb6b293b0c548f38b39", "Workers R2 Storage Bucket Item Read"],
          ]
          resources = jsonencode({ "com.cloudflare.edge.r2.bucket.${local.edge.account_id}_default_foundation-platform-tile-derivatives-prod" = "*" })
        },
      ]
    }
    "perfectory-ci-sccache-read" = {
      id       = "a9d24fb63118a0cbb3a055a166a3900d"
      policies = [
        {
          effect = "allow"
          groups = [
            ["6a018a9f2fc74eb6b293b0c548f38b39", "Workers R2 Storage Bucket Item Read"],
          ]
          resources = jsonencode({ "com.cloudflare.edge.r2.bucket.${local.edge.account_id}_default_perfectory-sccache" = "*" })
        },
      ]
    }
    "perfectory-ci-sccache-write" = {
      id       = "5cef9125e6fb0d3514415ec659bf40ac"
      policies = [
        {
          effect = "allow"
          groups = [
            ["2efd5506f9c8494dacb1fa10a3e7d5b6", "Workers R2 Storage Bucket Item Write"],
          ]
          resources = jsonencode({ "com.cloudflare.edge.r2.bucket.${local.edge.account_id}_default_perfectory-sccache" = "*" })
        },
      ]
    }
    "perfectory-ci-tofu-state" = {
      id       = "08bee3dd14ac023b9145f1b78ffbc9ba"
      policies = [
        {
          effect = "allow"
          groups = [
            ["2efd5506f9c8494dacb1fa10a3e7d5b6", "Workers R2 Storage Bucket Item Write"],
          ]
          resources = jsonencode({ "com.cloudflare.edge.r2.bucket.${local.edge.account_id}_default_foundation-platform-edge-settings-state-prod" = "*" })
        },
      ]
    }
    "perfectory-ci-workers-deploy" = {
      id       = "ce743fb834dcf8c649c4fbda6c3a5cbf"
      policies = [
        {
          effect = "allow"
          groups = [
            ["c8fed203ed3043cba015a93ad1616f1f", "Zone Read"],
            ["28f4b596e7d643029c524985477ae49a", "Workers Routes Write"],
          ]
          resources = jsonencode({ (local.zone["perfectory.io"]) = "*" })
        },
        {
          effect = "allow"
          groups = [
            ["09b2857d1c31407795e75e3fed8617a1", "D1 Write"],
            ["e086da7e2179491d91ee5f35b3ca210a", "Workers Scripts Write"],
            ["c1fde68c7bcc44588cbb6ddbc16d6480", "Account Settings Read"],
          ]
          resources = jsonencode({ "com.cloudflare.api.account.${local.edge.account_id}" = "*" })
        },
      ]
    }
    # The Lakekeeper canary's (aws-platform ci.canary, its value in the old dev rig's slot): account-wide R2, as
    # Lakekeeper vends R2 credentials only from an account token. Named for what uses it (was perfectory-lakekeeper-dev).
    "perfectory-ci-lakekeeper-canary" = {
      id       = "30c76e85c70b3f4ac6cf97e4a3ce3699"
      policies = [
        {
          effect = "allow"
          groups = [
            ["f45430d92e2b4a6cb9f94f2594c141b8", "Workers R2 SQL Read"],
            ["d229766a2f7f4d299f20eaa8c9b1fde9", "Workers R2 Data Catalog Write"],
            ["bf7481a1826f439697cb59a20b22293e", "Workers R2 Storage Write"],
          ]
          resources = jsonencode({ "com.cloudflare.api.account.${local.edge.account_id}" = "*" })
        },
      ]
    }
    "perfectory-lakekeeper-prod" = {
      id       = "b41ee39a3e42eee35f3c5ba426a7b31f"
      policies = [
        {
          effect = "allow"
          groups = [
            ["f45430d92e2b4a6cb9f94f2594c141b8", "Workers R2 SQL Read"],
            ["d229766a2f7f4d299f20eaa8c9b1fde9", "Workers R2 Data Catalog Write"],
            ["bf7481a1826f439697cb59a20b22293e", "Workers R2 Storage Write"],
          ]
          resources = jsonencode({ "com.cloudflare.api.account.${local.edge.account_id}" = "*" })
        },
      ]
    }
    "perfectory-r2-vend-prod" = {
      id       = "ba5d8fcb0dcc6921c64744590713e2f8"
      policies = [
        {
          effect = "allow"
          groups = [
            ["f45430d92e2b4a6cb9f94f2594c141b8", "Workers R2 SQL Read"],
            ["d229766a2f7f4d299f20eaa8c9b1fde9", "Workers R2 Data Catalog Write"],
            ["bf7481a1826f439697cb59a20b22293e", "Workers R2 Storage Write"],
          ]
          resources = jsonencode({ "com.cloudflare.api.account.${local.edge.account_id}" = "*" })
        },
      ]
    }
    "resource-center-derivatives-reader-prod" = {
      id       = "a6abd2e31e4b6203015a49d04ed9f2c9"
      policies = [
        {
          effect = "allow"
          groups = [
            ["6a018a9f2fc74eb6b293b0c548f38b39", "Workers R2 Storage Bucket Item Read"],
          ]
          resources = jsonencode({ "com.cloudflare.edge.r2.bucket.${local.edge.account_id}_default_resource-center-derivatives-prod" = "*" })
        },
      ]
    }
    "resource-center-derivatives-writer-prod" = {
      id       = "198c058d7c7a0f5512b83aae8f3cea2b"
      policies = [
        {
          effect = "allow"
          groups = [
            ["2efd5506f9c8494dacb1fa10a3e7d5b6", "Workers R2 Storage Bucket Item Write"],
            ["6a018a9f2fc74eb6b293b0c548f38b39", "Workers R2 Storage Bucket Item Read"],
          ]
          resources = jsonencode({ "com.cloudflare.edge.r2.bucket.${local.edge.account_id}_default_resource-center-derivatives-prod" = "*" })
        },
      ]
    }
    "resource-center-originals-reader-prod" = {
      id       = "929d8af4231521afc3c8f04f34160ccf"
      policies = [
        {
          effect = "allow"
          groups = [
            ["6a018a9f2fc74eb6b293b0c548f38b39", "Workers R2 Storage Bucket Item Read"],
          ]
          resources = jsonencode({ "com.cloudflare.edge.r2.bucket.${local.edge.account_id}_default_resource-center-originals-prod" = "*" })
        },
      ]
    }
    "resource-center-originals-writer-prod" = {
      id       = "c3b2aedbeb967ab212ca91d1056e11c3"
      policies = [
        {
          effect = "allow"
          groups = [
            ["2efd5506f9c8494dacb1fa10a3e7d5b6", "Workers R2 Storage Bucket Item Write"],
            ["6a018a9f2fc74eb6b293b0c548f38b39", "Workers R2 Storage Bucket Item Read"],
          ]
          resources = jsonencode({ "com.cloudflare.edge.r2.bucket.${local.edge.account_id}_default_resource-center-originals-prod" = "*" })
        },
      ]
    }
  }
}

import {
  for_each = local.imported
  to       = cloudflare_account_token.imported[each.key]
  id       = "${local.edge.account_id}/${each.value.id}"
}

moved {
  from = cloudflare_account_token.imported["perfectory-lakekeeper-dev"]
  to   = cloudflare_account_token.imported["perfectory-ci-lakekeeper-canary"]
}

resource "cloudflare_account_token" "imported" {
  for_each   = local.imported
  account_id = local.edge.account_id
  name       = each.key
  policies = [for policy in each.value.policies : {
    effect            = policy.effect
    permission_groups = [for group in policy.groups : { id = group[0] }]
    resources         = policy.resources
  }]
  # A new token is a new value nobody holds: the plan stops rather than replace one.
  lifecycle {
    prevent_destroy = true
  }
}
