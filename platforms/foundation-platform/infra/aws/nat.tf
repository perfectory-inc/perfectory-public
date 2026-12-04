# The platform's way out (W128 L3; contract network.egress): the private subnets' route to the internet goes through one
# NAT instance, made by fck-nat's official module (https://github.com/RaJiska/terraform-aws-fck-nat, v1.6.1, read at that
# tag): an Auto Scaling group of one in the contract's zone, which replaces a failed instance by itself (ha_mode), on the
# contract's instance type, with the Elastic IP below as its one address. Its role carries the workload boundary and has
# no SSM policy (no shell into it) and it takes no SSH key. Every task that moves to the private subnets goes out from
# that address; the contract records it (network.egress.address) for the providers that allowlist.
locals {
  egress = local.contract.network.egress
}

resource "aws_eip" "nat" {
  domain = "vpc"
  tags = {
    Name = "${local.project}-nat"
  }
}

module "nat" {
  source  = "RaJiska/fck-nat/aws"
  version = "1.6.1"

  name                     = "${local.project}-nat"
  vpc_id                   = aws_vpc.platform.id
  subnet_id                = aws_subnet.public[local.egress.nat.zone].id
  ha_mode                  = true
  instance_type            = local.egress.nat.instance_type
  eip_allocation_ids       = [aws_eip.nat.allocation_id]
  update_route_tables      = true
  route_tables_ids         = { private = aws_route_table.private.id }
  permissions_boundary_arn = local.workload_boundary
  attach_ssm_policy        = false
  use_cloudwatch_agent     = false
  use_ssh                  = false
}

# The address only: network.egress.address is written from it after the first apply.
output "nat_public_ip" {
  value = aws_eip.nat.public_ip
}
