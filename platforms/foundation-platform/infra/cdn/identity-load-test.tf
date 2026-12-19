# The load test's login flow (coordinator 2026-12-19; contract identity.rate_limit_reason): while
# identity.rate_limit.load_test_exempt_until_unix is set, requests to the issuer's host from the platform's way out
# (network.egress.address, the NAT's Elastic IP, where the login scenario goes out) skip the zone's rate limiting
# phase, and only until that time: a switch left on stops matching by itself. The zone has one custom rules entry
# point, the photo ruleset's (photos.tf), so the rule is one of its rules. The issuer's zone is this zone.
locals {
  issuer_host       = jsondecode(file("${path.module}/../../../identity-platform/config/identity-runtime-endpoints.contract.json")).public_issuer.host
  load_exempt_until = local.platform.identity.rate_limit.load_test_exempt_until_unix
  identity_load_test_rules = [for until in(local.load_exempt_until == null ? [] : [local.load_exempt_until]) : {
    ref               = "identity_load_test"
    description       = "The load test's login flow from the platform's way out, not counted until ${until} (contract identity.rate_limit)."
    expression        = "(http.host eq \"${local.issuer_host}\" and ip.src eq ${local.platform.network.egress.address} and http.request.timestamp.sec lt ${until})"
    action            = "skip"
    action_parameters = { phases = ["http_ratelimit"] }
    enabled           = true
  }]
}
