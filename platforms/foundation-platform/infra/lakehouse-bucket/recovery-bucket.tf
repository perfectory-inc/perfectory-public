# The retired host's Postgres backup bucket, emptied and then deleted (owner 2026-12-19, decision item 11). It holds only
# postgres/ (the host database's base backups and WAL, 12,570 objects, 166.5 GB, 2026-07-18..12-17, r2-list
# 2026-12-19) and no collected object, so nothing of Bronze is in it; the host's database moved to RDS (W130).
# This file is step one: the bucket imported, its lock cleared and every object expired after a day by its lifecycle
# list. Step two, once r2-list reads it empty, deletes this file, which deletes the bucket (no prevent_destroy), and
# with it the bucket's name everywhere: the keys scoped to it alone (the laptop's and the host's) then open nothing.
# This stack holds it because it is the stack cloudflare-apply.yml applies to R2 buckets with the edge apply token.

locals {
  recovery_bucket = one([
    for name, bucket in jsondecode(file("${path.module}/../../config/naming.contract.json")).buckets : name
    if bucket.purpose == "postgres-recovery"
  ])
}

import {
  to = cloudflare_r2_bucket.recovery
  id = "${var.account_id}/${local.recovery_bucket}/default"
}

resource "cloudflare_r2_bucket" "recovery" {
  account_id = var.account_id
  name       = local.recovery_bucket
}

# A lock outlasts a lifecycle rule, so whatever lock the bucket was given by hand goes first (the lock API takes the
# list whole).
resource "cloudflare_r2_bucket_lock" "recovery" {
  account_id  = var.account_id
  bucket_name = cloudflare_r2_bucket.recovery.name
  rules       = []
}

resource "cloudflare_r2_bucket_lifecycle" "recovery" {
  account_id  = var.account_id
  bucket_name = cloudflare_r2_bucket.recovery.name
  rules = [
    {
      id                                 = "the retired host's backups expire"
      enabled                            = true
      conditions                         = { prefix = "" }
      delete_objects_transition          = { condition = { type = "Age", max_age = 24 * 60 * 60 } }
      abort_multipart_uploads_transition = { condition = { type = "Age", max_age = 24 * 60 * 60 } }
    }
  ]
  depends_on = [cloudflare_r2_bucket_lock.recovery]
}
