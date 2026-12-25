# What Cloudflare alone sees, told to the alarms' Slack channel by Cloudflare itself: every other alarm is AWS's
# (contract alarms.route_reason), and AWS cannot see a tunnel lose its connections, an incident of Cloudflare's or a
# block it puts on our site. Cloudflare posts to a Slack incoming webhook; it cannot publish to our SNS topic, which
# takes signed AWS calls only.

variable "slack_webhook_url" {
  description = "The alarm channel's Slack incoming webhook (GitHub environment cloudflare-prod, PERFECTORY_CI_EDGE_SLACK_WEBHOOK): whoever holds it can post there."
  type        = string
  sensitive   = true
  validation {
    condition     = startswith(var.slack_webhook_url, "https://hooks.slack.com/services/")
    error_message = "Not a Slack incoming webhook."
  }
}

# Cloudflare posts a test message when it makes the webhook, so an address that does not work fails the apply.
# The state keeps the address: the Cloudflare provider has no write-only field for it; move it to one when it has (contract secrets.in_state).
resource "cloudflare_notification_policy_webhooks" "slack" {
  account_id = var.account_id
  name       = "perfectory-alarms-slack"
  url        = var.slack_webhook_url
}

locals {
  cloudflare_alerts = {
    # Every tunnel of the account, a new one too: each change of its health, the recovery among them.
    tunnel_health_event = { name = "perfectory tunnel health", filters = null }
    # Smaller incidents are many and rarely ours; the edge probe tells when one reaches us.
    incident_alert               = { name = "perfectory Cloudflare incident", filters = { incident_impact = ["INCIDENT_IMPACT_MAJOR", "INCIDENT_IMPACT_CRITICAL"] } }
    block_notification_new_block = { name = "perfectory site blocked by Cloudflare", filters = null }
    abuse_report_alert           = { name = "perfectory abuse report", filters = null }
  }
}

resource "cloudflare_notification_policy" "slack" {
  for_each   = local.cloudflare_alerts
  account_id = var.account_id
  name       = each.value.name
  alert_type = each.key
  enabled    = true
  mechanisms = { webhooks = [{ id = cloudflare_notification_policy_webhooks.slack.id }] }
  filters    = each.value.filters
}
