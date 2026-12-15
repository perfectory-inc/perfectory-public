# DNSSEC on the front zone (W141, owner 2026-12-12 "무료기능 붙여"): Cloudflare signs the zone's answers, so a
# resolver that validates refuses a forged or altered record for any host of it. Free on every plan
# (https://developers.cloudflare.com/dns/dnssec/). The zone's registrar is Cloudflare Registrar (RDAP, 2026-12-12), which
# reads the zone's CDS and CDNSKEY records and sends the DS record to the registry by itself, one to two days after
# DNSSEC is turned on (https://developers.cloudflare.com/registrar/get-started/enable-dnssec/); no hand step at a
# registrar. Until the DS lands the delegation stays unsigned and resolvers answer as before. The DNS-only CNAMEs of
# the front door (main.tf) and the ACM validation records are signed like every other record.
#
# The edge apply token's DNS Edit is the permission this needs (DNS Write, the provider's cloudflare_zone_dnssec,
# root ADR-0637). To turn it off later, the DS has to leave the registry first: setting status to disabled while it
# is published makes the zone fail validation.
resource "cloudflare_zone_dnssec" "front" {
  zone_id = data.cloudflare_zone.front.zone_id
  status  = "active"
  # Cloudflare reads the status back as pending from the time DNSSEC is turned on until the registry publishes the DS,
  # and as active after; so the plan saw active against pending and cloudflare-apply's drift check failed every run
  # from 2026-12-12 (#2378), which skipped the Workers deploy. The apply sets active once, at creation; what the zone
  # serves (DNSKEY, CDS, CDNSKEY) and what the registry delegates (DS) are read with DNS, not through this attribute.
  lifecycle {
    ignore_changes = [status]
  }
}
