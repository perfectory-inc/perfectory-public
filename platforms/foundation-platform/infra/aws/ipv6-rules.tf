# Each group with an IPv4 way out to the internet has the same one over IPv6: a client that finds an IPv6 address tries
# it first, and a group that lets IPv4 alone out drops the attempt without an answer. SES's SMTP endpoint has no IPv6
# address; the load test's instances stay on IPv4 (k6 prefers it) and the restore drill's sign-in opens and shuts its
# own way out (restore-sign-in.tf).
locals {
  ipv6_https = {
    tasks              = data.aws_security_group.tasks.id
    check              = aws_security_group.check.id
    restore_validation = aws_security_group.restore_validation.id
  }
  ipv6_tunnels = merge({
    data_api    = aws_security_group.data_api.id
    gongzzang   = aws_security_group.gongzzang.id
    identity    = aws_security_group.identity.id
    listing_api = aws_security_group.listing_api.id
    member_api  = aws_security_group.member_api.id
  }, local.staff_cutover ? { staff = aws_security_group.staff.id } : {})
}

resource "aws_vpc_security_group_egress_rule" "https_ipv6" {
  for_each          = local.ipv6_https
  security_group_id = each.value
  ip_protocol       = "tcp"
  from_port         = 443
  to_port           = 443
  cidr_ipv6         = "::/0"
}

resource "aws_vpc_security_group_egress_rule" "tunnel_ipv6" {
  for_each          = merge([for protocol in ["tcp", "udp"] : { for name, group in local.ipv6_tunnels : "${name}-${protocol}" => { group = group, protocol = protocol } }]...)
  security_group_id = each.value.group
  ip_protocol       = each.value.protocol
  from_port         = local.tunnel_edge_port
  to_port           = local.tunnel_edge_port
  cidr_ipv6         = "::/0"
}
