# The member API inside the VPC (contract member_api.internal): the services the list names reach the member task's port
# by a Cloud Map name, and nothing else does, as Zitadel's (identity-internal.tf). The public way in stays the tunnel,
# whose routes are the public document's; a route only a service asks takes that service's secret (member-api.tf).

locals {
  member_internal = local.member_api.internal
  # Each caller the contract may name, by its task's own group; a name the contract lists without one here fails
  # the plan, so no group is opened by hand.
  member_caller_groups = {
    listing_api = aws_security_group.listing_api.id
  }
  member_internal_url = "http://${local.member_internal.name}.${local.dagster.namespace}:${local.member_api_service.api_port}"
}

# ECS registers the member task once it runs, as the identity task; no health check config.
resource "aws_service_discovery_service" "member_api" {
  name = local.member_internal.name
  dns_config {
    namespace_id   = aws_service_discovery_private_dns_namespace.platform.id
    routing_policy = "MULTIVALUE"
    dns_records {
      type = "A"
      ttl  = 10
    }
  }
}

resource "aws_vpc_security_group_ingress_rule" "member_internal" {
  for_each                     = toset(local.member_internal.callers)
  security_group_id            = aws_security_group.member_api.id
  ip_protocol                  = "tcp"
  from_port                    = local.member_api_service.api_port
  to_port                      = local.member_api_service.api_port
  referenced_security_group_id = local.member_caller_groups[each.key]
}

resource "aws_vpc_security_group_egress_rule" "member_internal" {
  for_each                     = toset(local.member_internal.callers)
  security_group_id            = local.member_caller_groups[each.key]
  ip_protocol                  = "tcp"
  from_port                    = local.member_api_service.api_port
  to_port                      = local.member_api_service.api_port
  referenced_security_group_id = aws_security_group.member_api.id
}
