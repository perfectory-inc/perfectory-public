# The same way out over IPv6 as over IPv4 for this stack's tasks (infra/aws-base ipv6.tf says why). This stack is applied
# before the platform's, so the rules are there before the subnets hand out an IPv6 address.
resource "aws_vpc_security_group_egress_rule" "https_ipv6" {
  for_each = merge({
    authz              = aws_security_group.authz.id
    catalog            = aws_security_group.catalog.id
    database_bootstrap = aws_security_group.database_bootstrap.id
    reconciler         = aws_security_group.reconciler.id
  }, local.acceptance ? { probe = aws_security_group.probe.id } : {})
  security_group_id = each.value
  ip_protocol       = "tcp"
  from_port         = 443
  to_port           = 443
  cidr_ipv6         = "::/0"
}
