# The platform's APIs inside the VPC (contract <api>.internal): the services that say they call one (service-callers.tf)
# reach its port by a Cloud Map name, and nothing else does, as Zitadel's (identity-internal.tf). The public way in stays each API's tunnel, whose
# routes are the public document's; every route keeps its own door, whichever way it is asked.

locals {
  internal_apis = { for api, port in { data_api = local.data_api_service.api_port, listing_api = local.listing_api_service.port, member_api = local.member_api_service.api_port } : api => merge(local.contract[api].internal, { port = port }) }
  internal_urls = { for api, internal in local.internal_apis : api => "http://${internal.name}.${local.dagster.namespace}:${internal.port}" }
  # Each task by its own group; a caller without one here fails the plan, so no group is opened by hand.
  internal_groups = {
    data_api      = aws_security_group.data_api.id
    gongzzang_app = aws_security_group.gongzzang.id
    listing_api   = module.listing_api.security_group
    member_api    = aws_security_group.member_api.id
    # A Dagster run's, which is no service: collect.serving_edition_lane asks every data API task for its next edition.
    runs = data.aws_security_group.tasks.id
  }
  internal_calls = merge([for service in concat(values(local.our_services), [{ key = "runs", calls = ["data-api"] }]) : {
    for api in [for called in service.calls : replace(called, "-", "_") if !strcontains(called, ".")] : "${api}-${service.key}" => { api = api, caller = service.key }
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
