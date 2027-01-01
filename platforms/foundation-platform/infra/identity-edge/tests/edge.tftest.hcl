# What each public name leads to and who may pass: the tunnels' routes, the Access applications, the sign-in, the login's
# rate limit, the mail records and Cloudflare's own alerts. Cloudflare is a mock; Amazon's real provider plans with
# made-up credentials and no call. A token written write-only, what is never destroyed and what waits for what are not in
# a plan: orchestration/tests/test_identity_edge.py.
provider "aws" {
  region                      = "ap-northeast-2"
  access_key                  = "test"
  secret_key                  = "test"
  skip_credentials_validation = true
  skip_requesting_account_id  = true
  skip_metadata_api_check     = true
}
mock_provider "cloudflare" {
  mock_data "cloudflare_zone" {
    defaults = { zone_id = "00000000000000000000000000000000" }
  }
}
mock_provider "random" {}

variables {
  account_id        = "00000000000000000000000000000000"
  slack_webhook_url = "https://hooks.slack.com/services/synthetic"
  state_kms_key_id  = "alias/synthetic"
  state_kms_region  = "ap-northeast-2"
}

run "the_edge" {
  command = plan
  plan_options {
    target = [
      cloudflare_zero_trust_tunnel_cloudflared_config.identity, cloudflare_zero_trust_tunnel_cloudflared_config.console, cloudflare_zero_trust_tunnel_cloudflared_config.gongzzang,
      cloudflare_zero_trust_tunnel_cloudflared_config.member_api, cloudflare_zero_trust_tunnel_cloudflared_config.listing_api, cloudflare_zero_trust_tunnel_cloudflared_config.data_api,
      cloudflare_dns_record.issuer, cloudflare_dns_record.console, cloudflare_dns_record.gongzzang_origin, cloudflare_dns_record.member_api, cloudflare_dns_record.listing_api, cloudflare_dns_record.data_api,
      cloudflare_dns_record.mail_from_mx, cloudflare_dns_record.mail_from_spf, cloudflare_dns_record.inquiries_mx, cloudflare_dns_record.inquiries_sends_no_mail,
      cloudflare_ruleset.identity_rate_limit, cloudflare_workers_route.login_links, cloudflare_workers_script.login_links, cloudflare_notification_policy.slack, cloudflare_workers_script.api_edge,
      aws_secretsmanager_secret.tunnel, aws_secretsmanager_secret.staff_tunnel, aws_secretsmanager_secret.gongzzang_tunnel, aws_secretsmanager_secret.member_api_tunnel, aws_secretsmanager_secret.listing_api_edge, aws_secretsmanager_secret.data_api_tunnel,
    ]
  }
  override_data {
    target = data.aws_secretsmanager_secret_version.access_client
    values = { secret_string = "{\"client_id\":\"synthetic\",\"client_secret\":\"synthetic\",\"org_id\":\"1\"}" } # gitleaks:allow (synthetic)
  }
  override_resource {
    target = cloudflare_zero_trust_tunnel_cloudflared.identity
    values = { id = "identity" }
  }
  override_resource {
    target = cloudflare_zero_trust_tunnel_cloudflared.console
    values = { id = "console" }
  }
  override_resource {
    target = cloudflare_zero_trust_tunnel_cloudflared.gongzzang
    values = { id = "gongzzang" }
  }
  override_resource {
    target = cloudflare_zero_trust_tunnel_cloudflared.member_api
    values = { id = "member" }
  }
  override_resource {
    target = cloudflare_zero_trust_tunnel_cloudflared.listing_api
    values = { id = "listing" }
  }
  override_resource {
    target = cloudflare_zero_trust_tunnel_cloudflared.data_api
    values = { id = "data" }
  }
  override_resource {
    target = cloudflare_zero_trust_access_application.console
    values = { id = "console", aud = "console" }
  }
  override_resource {
    target = cloudflare_zero_trust_access_application.member_api
    values = { id = "member", aud = "member" }
  }
  override_resource {
    target = cloudflare_zero_trust_access_application.listing_api
    values = { id = "listing", aud = "listing" }
  }
  override_resource {
    target = cloudflare_zero_trust_access_application.data_api
    values = { id = "data", aud = "data" }
  }
  override_resource {
    target = cloudflare_zero_trust_access_identity_provider.console_zitadel
    values = { id = "zitadel" }
  }
  override_resource {
    target = cloudflare_zero_trust_access_policy.console
    values = { id = "staff" }
  }
  override_resource {
    target = cloudflare_zero_trust_access_policy.api_edge
    values = { id = "the edge" }
  }
  override_resource {
    target = cloudflare_zero_trust_access_service_token.api_edge
    values = { id = "the edge's token", client_id = "synthetic", client_secret = "synthetic" } # gitleaks:allow (synthetic)
  }
  override_resource {
    target = random_password.api_load_token
    values = { result = "synthetic" } # gitleaks:allow (synthetic)
  }
  override_resource {
    target = cloudflare_notification_policy_webhooks.slack
    values = { id = "the channel" }
  }

  # A rule without a path takes every path of its name; behind Access the tunnel itself asks for that application's token.
  assert {
    condition = { for name, each in {
      identity = cloudflare_zero_trust_tunnel_cloudflared_config.identity, console = cloudflare_zero_trust_tunnel_cloudflared_config.console, gongzzang = cloudflare_zero_trust_tunnel_cloudflared_config.gongzzang,
      member   = cloudflare_zero_trust_tunnel_cloudflared_config.member_api, listing = cloudflare_zero_trust_tunnel_cloudflared_config.listing_api, data = cloudflare_zero_trust_tunnel_cloudflared_config.data_api,
      } : name => concat([each.tunnel_id], [for rule in each.config.ingress : join(" ", concat(
        [coalesce(rule.hostname, "else")], rule.path == null ? [] : ["some paths"], ["->", rule.service],
        [for asked in [try(rule.origin_request.access, null)] : "by ${asked.team_name}'s token of ${join(",", asked.aud_tag)}" if try(asked.required, false)],
        [for asked in [try(rule.origin_request.http_host_header, null)] : "as ${asked}" if asked != null],
      ))]) } == {
      console   = ["console", "${local.console_host} -> http://127.0.0.1:3120 by ${local.access_team}'s token of console", "else -> http_status:404"]
      data      = ["data", "${local.data_api.hostname} some paths -> http://127.0.0.1:8080 by ${local.access_team}'s token of data", "else -> http_status:404"]
      gongzzang = ["gongzzang", "${local.gongzzang_hostname} -> http://127.0.0.1:3000", "${local.gongzzang_origin} -> http://127.0.0.1:3000 as ${local.gongzzang_hostname}", "else -> http_status:404"]
      identity  = ["identity", "${local.hostname} some paths -> http://localhost:3000", "${local.hostname} some paths -> http://localhost:8080", "else -> http_status:404"]
      listing   = ["listing", "${local.listing_api.hostname} some paths -> http://127.0.0.1:8080 by ${local.access_team}'s token of listing", "else -> http_status:404"]
      member    = ["member", "${local.member_api.hostname} some paths -> http://127.0.0.1:8080 by ${local.access_team}'s token of member", "else -> http_status:404"]
    }
    error_message = "A name leads elsewhere, to more of a service, or past the sign-in."
  }
  assert {
    condition = { for each in [cloudflare_dns_record.issuer, cloudflare_dns_record.console, cloudflare_dns_record.gongzzang_origin[0], cloudflare_dns_record.member_api, cloudflare_dns_record.listing_api, cloudflare_dns_record.data_api] : each.name => "${each.type} ${each.content} ${each.proxied}" } == {
      (local.hostname)            = "CNAME identity.cfargotunnel.com true", (local.console_host) = "CNAME console.cfargotunnel.com true", (local.gongzzang_origin) = "CNAME gongzzang.cfargotunnel.com true",
      (local.member_api.hostname) = "CNAME member.cfargotunnel.com true", (local.listing_api.hostname) = "CNAME listing.cfargotunnel.com true", (local.data_api.hostname) = "CNAME data.cfargotunnel.com true",
    }
    error_message = "A name resolves to another tunnel, or past Cloudflare."
  }

  # cloudflared reads a path as Go does, and so does this: which rule takes it, 2 being the 404. Nothing of Zitadel's
  # administration, its console or its closed old pages, and no way past a prefix by dots, %, or a backslash.
  assert {
    condition = { for path in [
      "/ui/v2/login/loginname", "/ui/v2/login/_next/static/x.js", "/oauth/v2/token", "/oauth/v2/keys", "/.well-known/openid-configuration", "/oidc/v1/userinfo", "/assets/v1/org/policy/label/logo.png", "/idps/callback",
      "/management/v1/orgs/me", "/admin/v1/instances", "/system/v1/instances", "/auth/v1/users/me", "/ui/console", "/ui/console/", "/debug/healthz", "/v2/users", "/zitadel.user.v2.UserService/X", "/ui/login/login", "/ui/login/register/org",
      "/xwell-known/x", "/oauth/v2/../../management/v1/orgs/me", "/ui/v2/login/..", "/oauth/v2/%2e%2e/management/v1", "/oauth/v2/..%2fmanagement", "/ui/v2/login\\..\\admin", "/oauth/v2/%2F..%2Fadmin", "/", "/oauth/v2/%2e%2e",
      ] : path => [for index, rule in cloudflare_zero_trust_tunnel_cloudflared_config.identity.config.ingress : index if rule.path == null || can(regex(coalesce(rule.path, "."), path))][0] if(
      [for index, rule in cloudflare_zero_trust_tunnel_cloudflared_config.identity.config.ingress : index if rule.path == null || can(regex(coalesce(rule.path, "."), path))][0] != 2) } == {
      "/ui/v2/login/loginname" = 0, "/ui/v2/login/_next/static/x.js" = 0,
      "/oauth/v2/token"        = 1, "/oauth/v2/keys" = 1, "/.well-known/openid-configuration" = 1, "/oidc/v1/userinfo" = 1, "/assets/v1/org/policy/label/logo.png" = 1, "/idps/callback" = 1,
    }
    error_message = "A path of the login is closed, or one of Zitadel's administration is open."
  }
  # Each service's tunnel takes every path its document describes, and no other.
  assert {
    condition = flatten([for name, each in { member = cloudflare_zero_trust_tunnel_cloudflared_config.member_api, listing = cloudflare_zero_trust_tunnel_cloudflared_config.listing_api, data = cloudflare_zero_trust_tunnel_cloudflared_config.data_api } : [
      for path in concat(keys(jsondecode(file("../../generated/openapi/${name}.v1.json")).paths), ["/", "/v1/", "/v1/none-such", "/healthz", "/metrics"]) : "${name} ${path}"
      if can(regex(each.config.ingress[0].path, path)) != contains(keys(jsondecode(file("../../generated/openapi/${name}.v1.json")).paths), path)
    ]]) == []
    error_message = "A described path is closed at its tunnel, or one that is not described is open."
  }

  # Anyone opens the web; the public reaches a service by the edge's token alone.
  assert {
    condition = { for name, each in {
      console = cloudflare_zero_trust_access_application.console, member = cloudflare_zero_trust_access_application.member_api, listing = cloudflare_zero_trust_access_application.listing_api, data = cloudflare_zero_trust_access_application.data_api,
      } : name => "${each.name} ${each.type} ${each.domain == join(",", [for to in each.destinations : to.uri]) ? each.domain : "two places"} by ${join(",", each.allowed_idps)} admits ${join(",", [for policy in each.policies : policy.id])}" } == {
      console = "dawneer self_hosted ${local.console_host} by zitadel admits staff"
      data    = "perfectory-data-api self_hosted ${local.data_api.hostname} by zitadel admits staff,the edge"
      listing = "perfectory-listing-api self_hosted ${local.listing_api.hostname} by zitadel admits staff,the edge"
      member  = "perfectory-member-api self_hosted ${local.member_api.hostname} by zitadel admits staff,the edge"
    }
    error_message = "Another is let in to what staff alone, or staff and the API edge, may open."
  }
  assert {
    condition = [for each in [cloudflare_zero_trust_access_policy.console, cloudflare_zero_trust_access_policy.api_edge] : "${each.decision} ${join(",", [for who in each.include : jsonencode({ for how, which in who : how => which if which != null })])}"] == [
      "allow {\"login_method\":{\"id\":\"zitadel\"}}", "non_identity {\"service_token\":{\"token_id\":\"the edge's token\"}}",
    ]
    error_message = "A policy lets in another than whom the staff's sign-in, or the edge's token, names."
  }
  # true would close every name of ours that no application guards.
  assert {
    condition     = cloudflare_zero_trust_organization.console.deny_unmatched_requests == false
    error_message = "Every name without an Access application is closed."
  }
  assert {
    condition = nonsensitive([for each in [cloudflare_zero_trust_access_identity_provider.console_zitadel] : [each.type, each.config.auth_url, each.config.token_url, each.config.certs_url, join(" ", each.config.scopes), tostring(each.config.pkce_enabled), each.config.email_claim_name]][0]) == [
      "oidc", "https://${local.hostname}/oauth/v2/authorize", "https://${local.hostname}/oauth/v2/token", "https://${local.hostname}/oauth/v2/keys", "openid email profile urn:zitadel:iam:org:id:1", "true", "email",
    ]
    error_message = "Staff sign in elsewhere, or without PKCE."
  }

  # Cloudflare's rules know no regular expression on our plan. What takes no password is not counted.
  assert {
    condition = [for each in cloudflare_ruleset.identity_rate_limit.rules : [each.expression, "${each.action} ${each.enabled}", "${each.ratelimit.requests_per_period} in ${each.ratelimit.period}s by ${join(",", sort(each.ratelimit.characteristics))}, for ${each.ratelimit.mitigation_timeout}s"]] == [[
      "(${join(" or ", [for path in ["/oauth/v2/", "/oidc/v1/", "/.well-known/", "/ui/v2/login", "/assets/v1/", "/idps/", "/ui/login/"] : "starts_with(http.request.uri.path, \"${path}\")"])}) and not (${join(" or ", [for path in ["/.well-known/", "/assets/v1/", "/ui/v2/login/_next/"] : "starts_with(http.request.uri.path, \"${path}\")"])})",
      "block true", "150 in 10s by cf.colo.id,ip.src, for 10s",
    ]]
    error_message = "A path that takes a password is not counted, or more passes before it is stopped."
  }
  assert {
    condition     = [cloudflare_workers_route.login_links.pattern, cloudflare_workers_route.login_links.script, tostring(cloudflare_workers_script.login_links.observability.enabled)] == ["${local.hostname}/ui/login/*", cloudflare_workers_script.login_links.script_name, "false"]
    error_message = "A mailed link opens nothing, or its one-time code is logged."
  }

  # Each tunnel's token goes to the task that runs its connector, by the name that task reads.
  assert {
    condition = [aws_secretsmanager_secret.tunnel.name, aws_secretsmanager_secret.staff_tunnel.name, aws_secretsmanager_secret.gongzzang_tunnel.name, aws_secretsmanager_secret.member_api_tunnel.name, aws_secretsmanager_secret.listing_api_edge.name, aws_secretsmanager_secret.data_api_tunnel.name,
      data.aws_secretsmanager_secret_version.access_client.secret_id] == [
      for each in [local.platform.identity.tunnel_secret, local.platform.staff.tunnel_secret, local.platform.gongzzang_app.tunnel_secret, local.platform.member_api.tunnel_secret, local.platform.listing_api.edge_secret, local.platform.data_api.tunnel_secret, local.platform.staff.access.client_secret] : each
    ]
    error_message = "A tunnel's token, or the sign-in's client, is kept under a name its reader does not ask for."
  }

  # A filter would leave a new tunnel unwatched.
  assert {
    condition = { for name, each in cloudflare_notification_policy.slack : name => "${each.enabled} to ${join(",", [for to in each.mechanisms.webhooks : to.id])} ${jsonencode({ for what, which in each.filters : what => which if which != null && try(length(which), 0) > 0 })}" } == {
      abuse_report_alert           = "true to the channel {}"
      block_notification_new_block = "true to the channel {}"
      incident_alert               = "true to the channel {\"incident_impact\":[\"INCIDENT_IMPACT_MAJOR\",\"INCIDENT_IMPACT_CRITICAL\"]}"
      tunnel_health_event          = "true to the channel {}"
    }
    error_message = "What Cloudflare alone sees is not told."
  }
  assert {
    condition     = nonsensitive(cloudflare_notification_policy_webhooks.slack.url == var.slack_webhook_url)
    error_message = "Cloudflare tells another address."
  }

  # A bounce comes back to SES; the inquiries' name only receives, and no one may send in it.
  assert {
    condition = { for each in concat([cloudflare_dns_record.mail_from_mx, cloudflare_dns_record.mail_from_spf], cloudflare_dns_record.inquiries_mx, values(cloudflare_dns_record.inquiries_sends_no_mail)) : "${each.name} ${each.type}" => each.content } == {
      "${local.smtp.mail_from_subdomain}.${local.smtp.domain} MX"  = "feedback-smtp.ap-northeast-2.amazonses.com"
      "${local.smtp.mail_from_subdomain}.${local.smtp.domain} TXT" = "\"v=spf1 include:amazonses.com ~all\""
      "${local.inquiry_domain} MX"                                 = "inbound-smtp.ap-northeast-2.amazonaws.com"
      "${local.inquiry_domain} TXT"                                = "\"v=spf1 -all\""
      "_dmarc.${local.inquiry_domain} TXT"                         = "\"v=DMARC1; p=reject\""
    }
    error_message = "A mail's record is another: a bounce is lost, or another may send in the inquiries' name."
  }

  # The table goes into the module: a binding holds 5 KB (the size itself is size-limits.tftest.hcl's).
  assert {
    condition = nonsensitive(sort([for each in cloudflare_workers_script.api_edge.bindings : "${each.name} ${each.type}"])) == tolist([
      "ACCESS_CLIENT_ID secret_text", "ACCESS_CLIENT_SECRET secret_text", "ALLOWED_ORIGINS plain_text", "LOAD_TOKEN secret_text", "LOAD_TOKEN_HEADER plain_text", "RETRY_AFTER_SECONDS plain_text",
      "SERVER_ADDRESS plain_text", "VIEWER_ADDRESS_ASN plain_text", "VIEWER_ADDRESS_HEADER plain_text", "VIEWER_IPV6_PREFIX_BITS plain_text", "VISITOR_RATE_LIMIT ratelimit",
    ])
    error_message = "The edge is told another thing, or shows a secret of its own."
  }
  assert {
    condition     = nonsensitive([for content in [cloudflare_workers_script.api_edge.content] : [strcontains(content, "const ROUTES = [];"), length(regexall("(?m)^import ", content))]][0]) == [false, 0]
    error_message = "The edge goes up without its routes, or asks for a file that is not there."
  }
  # Every operation of every document, each at its own service.
  assert {
    condition = nonsensitive(sort(flatten([for route in jsondecode(regex("(?m)^const ROUTES = (.*);$", cloudflare_workers_script.api_edge.content)[0]) : [for method in route.methods : "${route.origin} ${method} ${route.pattern}"]]))) == sort(flatten([
      for service, document in local.platform.api_edge.apis : [for path, operations in jsondecode(file("../../${document}")).paths : [for method in ["get", "put", "post", "delete", "patch"] :
    "${local.platform[service].hostname} ${upper(method)} ^${join("/", [for part in split("/", path) : replace(part, "/\\{[^}]+\\}/", "[^/]+")])}$" if contains(keys(operations), method)]]]))
    error_message = "The edge answers another operation than the documents describe, or asks another service for it."
  }
}
