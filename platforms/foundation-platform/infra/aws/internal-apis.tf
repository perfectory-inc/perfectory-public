# The platform's APIs inside the VPC (contract <api>.internal): the tasks the list names reach the API's port by a Cloud
# Map name, and nothing else does, as Zitadel's (identity-internal.tf). The public way in stays each API's tunnel, whose
# routes are the public document's; every route keeps its own door, whichever way it is asked.

locals {
  internal_apis = { for api in ["data_api", "listing_api", "member_api"] : api => merge(local.contract[api].internal, { port = local.contract[api].service.api_port }) }
  internal_urls = { for api, internal in local.internal_apis : api => "http://${internal.name}.${local.dagster.namespace}:${internal.port}" }
  # Each task the contract may name, by its own group; a name the contract lists without one here fails the plan, so no
  # group is opened by hand.
  internal_groups = {
    data_api      = aws_security_group.data_api.id
    gongzzang_app = aws_security_group.gongzzang.id
    listing_api   = aws_security_group.listing_api.id
    member_api    = aws_security_group.member_api.id
  }
  internal_calls = merge([for api, internal in local.internal_apis : {
    for caller in internal.callers : "${api}-${caller}" => { api = api, caller = caller }
  }]...)
}

# ECS registers each task once it runs, as the identity task; no health check config.
resource "aws_service_discovery_service" "internal" {
  for_each = local.internal_apis
  name     = each.value.name
  dns_config {
    namespace_id   = data.aws_service_discovery_dns_namespace.platform.id
    routing_policy = "MULTIVALUE"
    dns_records {
      type = "A"
      ttl  = 10
    }
  }
}

resource "aws_vpc_security_group_ingress_rule" "internal" {
  for_each                     = local.internal_calls
  security_group_id            = local.internal_groups[each.value.api]
  ip_protocol                  = "tcp"
  from_port                    = local.internal_apis[each.value.api].port
  to_port                      = local.internal_apis[each.value.api].port
  referenced_security_group_id = local.internal_groups[each.value.caller]
}

resource "aws_vpc_security_group_egress_rule" "internal" {
  for_each                     = local.internal_calls
  security_group_id            = local.internal_groups[each.value.caller]
  ip_protocol                  = "tcp"
  from_port                    = local.internal_apis[each.value.api].port
  to_port                      = local.internal_apis[each.value.api].port
  referenced_security_group_id = local.internal_groups[each.value.api]
}

# The member API's name and rules, made before the other two had theirs. Once applied, these three go.
moved {
  from = aws_service_discovery_service.member_api
  to   = aws_service_discovery_service.internal["member_api"]
}

moved {
  from = aws_vpc_security_group_ingress_rule.member_internal["listing_api"]
  to   = aws_vpc_security_group_ingress_rule.internal["member_api-listing_api"]
}

moved {
  from = aws_vpc_security_group_egress_rule.member_internal["listing_api"]
  to   = aws_vpc_security_group_egress_rule.internal["member_api-listing_api"]
}
