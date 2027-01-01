# The platform's APIs inside the VPC (contract <api>.internal): the services that say they call one (service-callers.tf)
# reach its port by a Cloud Map name, and nothing else does, as Zitadel's (identity-internal.tf). The public way in stays each API's tunnel, whose
# routes are the public document's; every route keeps its own door, whichever way it is asked.

locals {
  # How long a private name is held, and how long after it goes its copy still answers.
  internal_names      = jsondecode(file("${path.module}/../../config/internal-names.contract.json"))
  still_asked_seconds = local.internal_names.held_seconds + local.internal_names.spare_seconds

  internal_apis = { for api in ["data_api", "listing_api", "member_api"] : api => merge(local.contract[api].internal, { port = local.contract[api].service.api_port }) }
  internal_urls = { for api, internal in local.internal_apis : api => "http://${internal.name}.${local.dagster.namespace}:${internal.port}" }
  # Each task by its own group; a caller without one here fails the plan, so no group is opened by hand.
  internal_groups = {
    data_api      = aws_security_group.data_api.id
    gongzzang_app = aws_security_group.gongzzang.id
    listing_api   = aws_security_group.listing_api.id
    member_api    = aws_security_group.member_api.id
    # Zitadel's task, which is no service of ours: it tells the member service of its sign-in pages (contract
    # identity.hosted_sign_in).
    identity = aws_security_group.identity.id
    # A Dagster run's, which is no service: collect.serving_edition_switch asks every data API task for its next edition.
    runs = data.aws_security_group.tasks.id
  }
  internal_calls = merge([for service in concat(values(local.our_services), [{ key = "runs", calls = ["data-api"] }, { key = "identity", calls = ["member-api"] }]) : {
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
      ttl  = local.internal_names.held_seconds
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
