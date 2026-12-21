# Members' mail from Gongzzang (contract gongzzang_app.mail): the SES domain identity of the sending-only subdomain and the
# records that make its mail verified and aligned, as mail.tf does for the identity provider's (SES developer guide, Easy
# DKIM and Using a custom MAIL FROM domain), plus the subdomain's own DMARC record. All of it waits for the zone: until the
# zone's id is one of ci.cloudflare.zones (launch day) the stack plans nothing here.
locals {
  gongzzang_mail       = local.gongzzang.mail
  gongzzang_mail_zone  = lookup(local.platform.ci.cloudflare.zones, local.gongzzang_mail.zone, "") # "" not null: validate wants zone_id set even at count 0
  gongzzang_mail_ready = local.gongzzang_mail_zone != ""
  gongzzang_mail_from  = "${local.gongzzang_mail.mail_from_subdomain}.${local.gongzzang_mail.domain}"
}

resource "aws_sesv2_email_identity" "gongzzang_mail" {
  count          = local.gongzzang_mail_ready ? 1 : 0
  email_identity = local.gongzzang_mail.domain
}

resource "aws_sesv2_email_identity_mail_from_attributes" "gongzzang_mail" {
  count                  = local.gongzzang_mail_ready ? 1 : 0
  email_identity         = aws_sesv2_email_identity.gongzzang_mail[0].email_identity
  mail_from_domain       = local.gongzzang_mail_from
  behavior_on_mx_failure = "USE_DEFAULT_VALUE"
}

resource "cloudflare_dns_record" "gongzzang_mail_dkim" {
  count   = local.gongzzang_mail_ready ? 3 : 0
  zone_id = local.gongzzang_mail_zone
  name    = "${aws_sesv2_email_identity.gongzzang_mail[0].dkim_signing_attributes[0].tokens[count.index]}._domainkey.${local.gongzzang_mail.domain}"
  type    = "CNAME"
  content = "${aws_sesv2_email_identity.gongzzang_mail[0].dkim_signing_attributes[0].tokens[count.index]}.dkim.amazonses.com"
  proxied = false
  ttl     = 1
  comment = "SES Easy DKIM of Gongzzang's members' mail (contract gongzzang_app.mail)"
}

resource "cloudflare_dns_record" "gongzzang_mail_from_mx" {
  count    = local.gongzzang_mail_ready ? 1 : 0
  zone_id  = local.gongzzang_mail_zone
  name     = local.gongzzang_mail_from
  type     = "MX"
  content  = "feedback-smtp.${local.platform.region}.amazonses.com"
  priority = 10
  ttl      = 1
  comment  = "SES custom MAIL FROM of Gongzzang's members' mail (contract gongzzang_app.mail)"
}

resource "cloudflare_dns_record" "gongzzang_mail_from_spf" {
  count   = local.gongzzang_mail_ready ? 1 : 0
  zone_id = local.gongzzang_mail_zone
  name    = local.gongzzang_mail_from
  type    = "TXT"
  content = "\"v=spf1 include:amazonses.com -all\""
  ttl     = 1
  comment = "SES custom MAIL FROM of Gongzzang's members' mail (contract gongzzang_app.mail)"
}

resource "cloudflare_dns_record" "gongzzang_mail_dmarc" {
  count   = local.gongzzang_mail_ready ? 1 : 0
  zone_id = local.gongzzang_mail_zone
  name    = "_dmarc.${local.gongzzang_mail.domain}"
  type    = "TXT"
  content = "\"${local.gongzzang_mail.dmarc}\""
  ttl     = 1
  comment = "DMARC of Gongzzang's sending-only subdomain (contract gongzzang_app.mail)"
}
