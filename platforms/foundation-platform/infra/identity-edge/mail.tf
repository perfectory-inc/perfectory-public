# The identity provider's mail domain (contract identity.smtp, W130c, coordinator 2026-12-10, owner approved): the SES
# domain identity and the DNS records that verify it, together, so no hand step sits between them (SES developer guide,
# Easy DKIM and Using a custom MAIL FROM domain). Easy DKIM always gives three tokens, each a CNAME to SES's key; the
# MAIL FROM subdomain gets SES's feedback MX and its own SPF, so the bounce domain aligns with the sender's. The apex SPF
# already includes amazonses.com and the DMARC record (p=none) is the mailbox provider's: neither is touched here.
locals {
  smtp      = local.platform.identity.smtp
  mail_from = "${local.smtp.mail_from_subdomain}.${local.smtp.domain}"
}

resource "aws_sesv2_email_identity" "mail" {
  email_identity = local.smtp.domain
}

resource "aws_sesv2_email_identity_mail_from_attributes" "mail" {
  email_identity         = aws_sesv2_email_identity.mail.email_identity
  mail_from_domain       = local.mail_from
  behavior_on_mx_failure = "USE_DEFAULT_VALUE"
}

resource "cloudflare_dns_record" "dkim" {
  count   = 3
  zone_id = data.cloudflare_zone.issuer.zone_id
  name    = "${aws_sesv2_email_identity.mail.dkim_signing_attributes[0].tokens[count.index]}._domainkey.${local.smtp.domain}"
  type    = "CNAME"
  content = "${aws_sesv2_email_identity.mail.dkim_signing_attributes[0].tokens[count.index]}.dkim.amazonses.com"
  proxied = false
  ttl     = 1
  comment = "SES Easy DKIM of the identity provider's mail (contract identity.smtp)"
}

resource "cloudflare_dns_record" "mail_from_mx" {
  zone_id  = data.cloudflare_zone.issuer.zone_id
  name     = local.mail_from
  type     = "MX"
  content  = "feedback-smtp.${local.platform.region}.amazonses.com"
  priority = 10
  ttl      = 1
  comment  = "SES custom MAIL FROM of the identity provider's mail (contract identity.smtp)"
}

resource "cloudflare_dns_record" "mail_from_spf" {
  zone_id = data.cloudflare_zone.issuer.zone_id
  name    = local.mail_from
  type    = "TXT"
  content = "\"v=spf1 include:amazonses.com ~all\""
  ttl     = 1
  comment = "SES custom MAIL FROM of the identity provider's mail (contract identity.smtp)"
}

# The MAIL FROM subdomain's MX and SPF were already in the zone, identical (cloudflare-apply 48655526163, 2026-12-10:
# "An identical record already exists"; DoH: 10 feedback-smtp.ap-northeast-2.amazonses.com, "v=spf1 include:amazonses.com
# ~all", TTL 300), made by hand for SES before this stack: adopted as they are, by import, as #2226 adopted the console
# edge. One-time: the blocks and their lookups go once the state holds them (cleanup ledger).
data "cloudflare_dns_records" "mail_from" {
  for_each = toset(["MX", "TXT"])
  zone_id  = data.cloudflare_zone.issuer.zone_id
  type     = each.key
  name = {
    exact = local.mail_from
  }
}

import {
  to = cloudflare_dns_record.mail_from_mx
  id = "${data.cloudflare_zone.issuer.zone_id}/${one(data.cloudflare_dns_records.mail_from["MX"].result).id}"
}

import {
  to = cloudflare_dns_record.mail_from_spf
  id = "${data.cloudflare_zone.issuer.zone_id}/${one(data.cloudflare_dns_records.mail_from["TXT"].result).id}"
}
