# The agent memory's backups (tools/agent-memory): ai-server's daily pg_dump of Hindsight, written by a key pair
# scoped to this bucket alone that lives only in the host's ~/agent-memory/.env. A tooling bucket, outside the data
# names (jobs/platform.definition.json buckets_reason), private: no public access, no custom domain. It sits in this
# stack because this is the stack cloudflare-apply.yml applies to make R2 buckets.

locals {
  agent_memory_backups_bucket = "perfectory-agent-memory-backups"
}

resource "cloudflare_r2_bucket" "agent_memory_backups" {
  account_id = var.account_id
  name       = local.agent_memory_backups_bucket
}

# Every backup is kept 35 days, the one daily-backup retention (the platform database's daily backups keep as long).
resource "cloudflare_r2_bucket_lifecycle" "agent_memory_backups" {
  account_id  = var.account_id
  bucket_name = cloudflare_r2_bucket.agent_memory_backups.name
  rules = [
    {
      id                                 = "backups expire after 35 days"
      enabled                            = true
      conditions                         = { prefix = "" }
      delete_objects_transition          = { condition = { type = "Age", max_age = 35 * 24 * 60 * 60 } }
      abort_multipart_uploads_transition = { condition = { type = "Age", max_age = 24 * 60 * 60 } }
    }
  ]
}

output "agent_memory_backups_bucket" {
  description = "The bucket ai-server's Hindsight backup writes."
  value       = cloudflare_r2_bucket.agent_memory_backups.name
}
