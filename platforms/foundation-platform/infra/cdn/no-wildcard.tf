# No wildcard record in the platform's zone (the contract's): an undeclared name must not resolve. A hand-made `*.perfectory.io`
# (proxied CNAME to the apex, made in the dashboard 2025-08-13) answered every unknown name with a 521, so a
# removed host like web-preview kept resolving; it was deleted 2026-12-21. A wildcard made again fails this
# stack's plan, which the daily edge run (cloudflare-apply, --require-no-changes) runs.
data "cloudflare_dns_records" "wildcard" {
  zone_id = data.cloudflare_zone.front.zone_id
  name    = { startswith = "*." }
  lifecycle {
    postcondition {
      condition     = length(self.result) == 0
      error_message = "A wildcard DNS record is in ${local.contract.zone}: ${join(", ", [for record in self.result : record.name])}. Every host gets its own record."
    }
  }
}
