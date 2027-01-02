# The inquiry address's domain (contract member_api.inquiry.address): its SES identity, which SES asks for before it
# receives, with the Easy DKIM records that verify it, and the MX that sends the domain's mail to SES. All of it waits for
# the address and its zone; infra/aws inquiries.tf keeps what is received.
locals {
  inquiry_domain = try(split("@", local.platform.member_api.inquiry.address)[1], "")
  inquiry_zone   = lookup(local.platform.ci.cloudflare.zones, local.inquiry_domain, "")
}

resource "aws_sesv2_email_identity" "inquiries" {
  count          = local.inquiry_zone != "" ? 1 : 0
  email_identity = local.inquiry_domain
}

resource "cloudflare_dns_record" "inquiries_dkim" {
  count   = local.inquiry_zone != "" ? 3 : 0
  zone_id = local.inquiry_zone
  name    = "${aws_sesv2_email_identity.inquiries[0].dkim_signing_attributes[0].tokens[count.index]}._domainkey.${local.inquiry_domain}"
  type    = "CNAME"
  content = "${aws_sesv2_email_identity.inquiries[0].dkim_signing_attributes[0].tokens[count.index]}.dkim.amazonses.com"
  proxied = false
  ttl     = 1
  comment = "SES Easy DKIM of the inquiry address's domain (contract member_api.inquiry)"
}

resource "cloudflare_dns_record" "inquiries_mx" {
  count    = local.inquiry_zone != "" ? 1 : 0
  zone_id  = local.inquiry_zone
  name     = local.inquiry_domain
  type     = "MX"
  content  = "inbound-smtp.${local.platform.region}.amazonaws.com"
  priority = 10
  ttl      = 1
  comment  = "SES receives the inquiry address's mail (contract member_api.inquiry)"
}

# The domain only receives: no mail is sent in its name, and a receiver refuses any that claims to be (RFC 7208 "-all",
# RFC 7489 p=reject, which its subdomains inherit). A sender in this name needs these two changed first.
resource "cloudflare_dns_record" "inquiries_sends_no_mail" {
  for_each = local.inquiry_zone != "" ? {
    (local.inquiry_domain)           = "v=spf1 -all"
    "_dmarc.${local.inquiry_domain}" = "v=DMARC1; p=reject"
  } : {}
  zone_id = local.inquiry_zone
  name    = each.key
  type    = "TXT"
  content = "\"${each.value}\""
  ttl     = 1
  comment = "No mail is sent in this name (contract member_api.inquiry)"
}
