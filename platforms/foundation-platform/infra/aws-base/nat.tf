# The platform's way out (W128 L3; contract network.egress): the private subnets' route to the internet goes through one
# NAT instance (scale-ledger S19), made by fck-nat's official module (https://github.com/RaJiska/terraform-aws-fck-nat, v1.6.1, copied
# unchanged into ./fck-nat but for one lifecycle line on its security group, which says why; the stack's own
# required_version pins OpenTofu): an Auto Scaling group of one in the contract's zone, which replaces a failed instance by itself (ha_mode), on the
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

# The contract's image by its exact name. AWS hides a public image two years after it is published; it still starts.
data "aws_ami" "nat" {
  owners             = ["568608671756"] # fck-nat's publisher
  include_deprecated = true
  filter {
    name   = "name"
    values = [local.egress.nat.image]
  }
}

module "nat" {
  source    = "./fck-nat"
  providers = { aws = aws.shared }

  name                     = "${local.project}-nat"
  vpc_id                   = aws_vpc.platform.id
  subnet_id                = aws_subnet.public[local.egress.nat.zone].id
  ha_mode                  = true
  instance_type            = local.egress.nat.instance_type
  ami_id                   = data.aws_ami.nat.id
  eip_allocation_ids       = [aws_eip.nat.allocation_id]
  update_route_tables      = true
  # A change of the launch template (the type, the AMI, the ENI a new zone makes) replaces the instance by the group's
  # instance refresh, the module's own rollout (min healthy 0: the ENI is freed before the new instance takes it), not
  # at the next failure (W147: c6gn.medium in 2a to c6g.medium in 2c).
  auto_rollout             = true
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

# The way out near its ceiling (contract alarms.nat_saturated, coordinator 2026-12-08): the instance's NetworkOut, by
# its Auto Scaling group so a replaced instance keeps the alarm, at or above the share of its type's baseline bandwidth
# (EC2's own figure, Gbps) in every 5-minute period of the window. On 2026-12-05 the first size sat at its baseline
# for an hour and a load's upload failed before anything told.
data "aws_ec2_instance_type" "nat" {
  instance_type = local.egress.nat.instance_type
}

locals {
  nat_saturated = local.contract.alarms.nat_saturated
  # Bytes in one 5-minute period at the baseline: Gbps x 1e9 / 8 bits x 300 s. A set of one card (one()).
  nat_baseline_bytes_per_period = one(data.aws_ec2_instance_type.nat.network_cards).baseline_bandwidth * 1e9 / 8 * 300
}

resource "aws_cloudwatch_metric_alarm" "nat_saturated" {
  alarm_name          = "${local.project}-nat-saturated"
  alarm_description   = "The NAT instance (${local.egress.nat.instance_type}) has sent over ${local.nat_saturated.percent} % of its baseline bandwidth for ${local.nat_saturated.window_minutes} minutes: loads' uploads to R2 slow and may fail; measure it and raise network.egress.nat.instance_type in the contract."
  namespace           = "AWS/EC2"
  metric_name         = "NetworkOut"
  dimensions          = { AutoScalingGroupName = module.nat.name }
  statistic           = "Sum"
  period              = 300
  evaluation_periods  = local.nat_saturated.window_minutes / 5
  datapoints_to_alarm = local.nat_saturated.window_minutes / 5
  threshold           = local.nat_baseline_bytes_per_period * local.nat_saturated.percent / 100
  comparison_operator = "GreaterThanOrEqualToThreshold"
  treat_missing_data  = "notBreaching"
}
