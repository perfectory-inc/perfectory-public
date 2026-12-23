# The IPv6 way out of the private subnets (contract network.egress.ipv6): an egress-only internet gateway, which lets
# nothing in and costs nothing, so what a task exchanges with a host that has an IPv6 address (R2 above all) does not
# pass the NAT instance. A host with none (every Korean public provider, ghcr.io, most of AWS's own names) is still
# reached over IPv4 through the NAT, from the one address providers know. A task gets an IPv6 address when it starts in
# a subnet that has a block (Amazon ECS developer guide, "Fargate task networking": the VPC and the subnet dual-stack,
# the account setting dualStackIPv6, on by default).

resource "aws_egress_only_internet_gateway" "platform" {
  vpc_id = aws_vpc.platform.id
  tags = {
    Name = local.project
  }
}

resource "aws_route" "private_ipv6" {
  route_table_id              = aws_route_table.private.id
  destination_ipv6_cidr_block = "::/0"
  egress_only_gateway_id      = aws_egress_only_internet_gateway.platform.id
}
