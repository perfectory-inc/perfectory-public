# The Seoul front door as code: a CloudFront distribution in front of each Cloudflare
# Worker Korean visitors read, its ACM certificate (us-east-1, validated through the Cloudflare zone),
# the DNS-only CNAME of each door config/cdn-front-door.contract.json has switched to CloudFront, and
# the zero-spend budget of the front door's own CloudFront spend, and the zone's photo transformations
# (photos.tf). GitHub Actions applies it (.github/workflows/cloudflare-apply.yml,
# scripts/deploy/aws-stack.py): AWS as the role perfectory-ci-cloudflare (in the platform
# account, allowed only infra/cdn/apply-policy.json), the zone with the edge apply token.
# The values are read from the files that decide them, never copied here: the doors, their origins,
# the caching and the budget from the front door contract, each gateway's public hostname from the
# R2 connection contract (generated from jobs/platform.definition.json).

terraform {
  required_version = "1.13.13"
  required_providers {
    aws = {
      source  = "hashicorp/aws"
      version = "6.72.0"
    }
    cloudflare = {
      source  = "cloudflare/cloudflare"
      version = "5.30.0"
    }
  }
  # The edge stacks' state bucket under its own key; aws-stack.py passes bucket, key, endpoint and the
  # bucket's R2 key pair (config/aws-platform.contract.json ci.cloudflare).
  backend "s3" {
    region                      = "auto"
    use_lockfile                = true
    use_path_style              = true
    skip_credentials_validation = true
    skip_region_validation      = true
    skip_requesting_account_id  = true
    skip_metadata_api_check     = true
    skip_s3_checksum            = true
  }
  # Encrypted with the edge state key in the platform account's KMS (alias/perfectory-edge-state): the
  # role perfectory-ci-cloudflare and the SSO admin read it, and no passphrase exists. The host's apply
  # rewrote the state with the key once (W123 P4a, the passphrase as the fallback); the fallback is gone
  # since. The key provider and method names are kept: a renamed one cannot read what it wrote.
  encryption {
    # Each data key is bound to this stack (KMS encryption context, shown in CloudTrail): a state of another edge
    # stack under the same key does not decrypt here. The method edge (the old name, no context) reads a state
    # written before the context (W142b, 2026-12-16) until this stack's next apply rewrites it; it goes once every
    # edge stack has applied since.
    key_provider "aws_kms" "edge_stack" {
      kms_key_id         = var.state_kms_key_id
      region             = var.state_kms_region
      key_spec           = "AES_256"
      encryption_context = { opentofu_stack = "cdn" }
    }
    key_provider "aws_kms" "edge" {
      kms_key_id = var.state_kms_key_id
      region     = var.state_kms_region
      key_spec   = "AES_256"
    }
    method "aes_gcm" "edge_stack" {
      keys = key_provider.aws_kms.edge_stack
    }
    method "aes_gcm" "edge" {
      keys = key_provider.aws_kms.edge
    }
    state {
      method   = method.aes_gcm.edge_stack
      enforced = true
      fallback {
        method = method.aes_gcm.edge
      }
    }
    plan {
      method   = method.aes_gcm.edge_stack
      enforced = true
    }
  }
}

variable "state_kms_key_id" {
  description = "The edge state key: alias/perfectory-edge-state in the platform account (W123)."
  type        = string
}

variable "state_kms_region" {
  description = "The region of the edge state key (the platform account's region)."
  type        = string
}

locals {
  contract = jsondecode(file("${path.module}/../../config/cdn-front-door.contract.json"))
  r2       = jsondecode(file("${path.module}/../../config/r2-connections.contract.json"))
  platform = jsondecode(file("${path.module}/../../config/aws-platform.contract.json"))
  api_keys = jsondecode(file("${path.module}/../../config/api-keys.contract.json"))
  # The budget tells the platform's alarm topic, which AWS Chatbot carries to Slack;
  # the topic lets budgets.amazonaws.com publish for this account (infra/aws).
  alarm_topic = "arn:aws:sns:${local.platform.region}:${local.platform.account.id}:${local.platform.alarms.topic}"
  # The members' applications' public hostnames: the host of each one's first redirect URI, as infra/identity-edge and
  # infra/aws read the product's.
  application_hostnames = {
    for app in jsondecode(file("${path.module}/../../../identity-platform/config/member-applications.v1.json")).applications :
    app.name => regex("^https://([^/]+)/", app.redirect_uris[0])[0]
  }
  # Each front: one distribution on its public hostname, in its zone (the contract's, or for a
  # product's front its hostname's).
  fronts = {
    for name, front in local.contract.fronts : name => {
      public_hostname = try(front.public_hostname, local.application_hostnames[front.application])
      zone            = try(regex("[^.]+\\.[^.]+$", local.application_hostnames[front.application]), local.contract.zone)
      default_door    = front.default_door
      http            = try(front.http, "redirect-to-https")
    }
  }
  doors = {
    for name, door in local.contract.doors : name => {
      front           = door.front
      origin_hostname = door.origin_hostname
      read_timeout    = try(door.read_timeout_seconds, local.contract.origin.read_timeout_seconds)
      caching         = door.caching
      paths           = door.paths
    }
  }
  # The web's static files of the releases a window may still have open (contract gongzzang_app.kept_static): the store,
  # then the web, whose 404 no one keeps. So a store that is empty, closed to the front or down changes no answer.
  kept_static        = local.platform.gongzzang_app.kept_static
  kept_static_store  = "kept-static-store"
  kept_static_fronts = { gongzzang = local.kept_static }
  # The balanced services' paths (../doors reads them from the public documents), which go to the load balancer.
  balanced = [for name in local.contract.load_balancer.services : module.doors.services[name]]
  # Every front's path behaviours, in order: the photo paths of a photo host first (CloudFront takes the first
  # behaviour that matches, and /media/* would match a listing photo's sizes), then each door's paths.
  # The public files and their sizes, which may be closed (contract cache.media_ttl_seconds).
  media_paths = ["/media/*", local.photo_path_pattern]
  behaviours = {
    for name, front in local.fronts : name => concat(
      flatten([for door_name, door in local.doors : [
        { path = local.marked_photo_path, origin = door_name, cache = "none" }
      ] if door.front == name && contains(local.photo_hosts, door.origin_hostname)]),
      flatten([for door_name, door in local.doors : [
        { path = local.photo_path_pattern, origin = "${door_name}-photos", cache = "origin" }
      ] if door.front == name && contains(local.photo_hosts, door.origin_hostname)]),
      [for front_name, kept in local.kept_static_fronts : { path = "/${kept.prefix}*", origin = "kept-static", cache = "origin" } if front_name == name],
      flatten([for door_name, door in local.doors : [
        for path in door.paths : { path = path, origin = door_name, cache = door.caching == "origin" ? "origin" : "pass-through" }
      ] if door.front == name]),
      flatten([for service in local.balanced : [
        for path in service.kept : { path = path, origin = "load-balancer", cache = "kept" }
      ] if service.front == name]),
      flatten([for service in local.balanced : [
        for path in service.paths : { path = path, origin = "load-balancer", cache = "balanced" }
      ] if service.front == name]),
    )
  }
  # The queries a fronted gateway accepts (r2-connections request_path.accepted_queries, e.g. the building lane's
  # schema=2): in the cache key, so they reach the Worker; every other query stays behind.
  query_keys = sort(distinct(flatten([for name, door in local.contract.doors : [
    for query in try(local.r2[door.gateway].request_path.accepted_queries, local.r2[split(".", door.gateway)[0]][split(".", door.gateway)[1]].request_path.accepted_queries, []) :
    split("=", query)[0]
  ]])))
  # What a person may close (contract closing), by the paths it has: each service, and each act.
  closable = merge(
    { for service, expressions in module.doors.closable : service => [[null, join("|", expressions)]] },
    { for act, each in local.contract.closing.acts : act => concat(
      [for one in flatten([for api, ids in try(each.operations, {}) : [for id in ids : module.doors.operations[api][id]]]) : [[one.method], one.expression]],
      [for path in try(each.paths, []) : [null, "^${path}"]],
    ) },
  )
  # {a function: its front, and the headers it hands on}: each front's own, and one for its paths that go to our services.
  front_functions = merge(
    { for name in keys(local.fronts) : name => { front = name, headers = [] } },
    { for name in distinct([for service in local.balanced : service.front]) : "${name}-balanced" => { front = name, headers = local.service_headers } },
  )
  service_headers = [for name in concat(local.contract.load_balancer.headers, [local.r2.visitor_rate_limit.viewer_address_header, local.api_keys.header, local.api_keys.id_header]) : lower(name)]
  front_source    = file("${path.module}/front.js")
  front_tag       = "const FRONT = { closable: {}, relay: '', origins: [], headers: [] };"
  front_code = { for name, each in local.front_functions : name => replace(local.front_source, local.front_tag, "const FRONT = ${jsonencode({
    # The default door of a product's front is the product's web: closed whole by the front's name.
    closable = merge(local.closable, try({ (local.contract.fronts[each.front].application) = [[null, "^"]] }, {}))
    relay    = try(local.contract.fronts[each.front].relay, "")
    origins  = local.r2.browser_origins.origins
    headers  = each.headers
  })};") }
  every_method = ["GET", "HEAD", "OPTIONS", "PUT", "POST", "PATCH", "DELETE"]
}

# A browser keeps an answer as long as the answer itself says (0: Respect Existing Headers). The zone's default, four
# hours, is written over any shorter max-age that leaves Cloudflare's cache and onto an answer that names none.
resource "cloudflare_zone_setting" "browser_cache_ttl" {
  zone_id    = data.cloudflare_zone.front.zone_id
  setting_id = "browser_cache_ttl"
  value      = 0
}

provider "aws" {
  # CloudFront's certificates live in us-east-1; CloudFront and Budgets are global. The credentials are
  # the caller's: in CI the role the workflow assumed, on the laptop AWS_PROFILE.
  region              = "us-east-1"
  allowed_account_ids = [local.platform.account.id]
  default_tags {
    tags = {
      managed-by = "opentofu"
      decision   = "root-adr-0461"
    }
  }
}

provider "cloudflare" {}

data "cloudflare_zone" "front" {
  filter = {
    name = local.contract.zone
  }
}

# Each zone a front's hostname is in: its ACM validation record and its CNAME go there.
data "cloudflare_zone" "served" {
  for_each = toset([for front in local.fronts : front.zone])
  filter = {
    name = each.key
  }
}

moved {
  from = aws_acm_certificate.door["api"]
  to   = aws_acm_certificate.front["api"]
}

moved {
  from = cloudflare_dns_record.validation["api"]
  to   = cloudflare_dns_record.front_validation["api"]
}

moved {
  from = aws_acm_certificate_validation.door["api"]
  to   = aws_acm_certificate_validation.front["api"]
}

moved {
  from = aws_cloudfront_distribution.door["api"]
  to   = aws_cloudfront_distribution.front["api"]
}

moved {
  from = cloudflare_dns_record.door["api"]
  to   = cloudflare_dns_record.front["api"]
}

resource "aws_acm_certificate" "front" {
  for_each          = local.fronts
  domain_name       = each.value.public_hostname
  validation_method = "DNS"
  lifecycle {
    create_before_destroy = true
  }
}

# One validation name per certificate (one hostname each), DNS-only: ACM must see the record itself.
resource "cloudflare_dns_record" "front_validation" {
  for_each = local.fronts
  zone_id  = data.cloudflare_zone.served[each.value.zone].zone_id
  name     = trimsuffix(one(aws_acm_certificate.front[each.key].domain_validation_options).resource_record_name, ".")
  type     = one(aws_acm_certificate.front[each.key].domain_validation_options).resource_record_type
  content  = trimsuffix(one(aws_acm_certificate.front[each.key].domain_validation_options).resource_record_value, ".")
  proxied  = false
  ttl      = 60
  comment  = "ACM validation of the ${each.key} front"
}

resource "aws_acm_certificate_validation" "front" {
  for_each                = local.fronts
  certificate_arn         = aws_acm_certificate.front[each.key].arn
  validation_record_fqdns = [cloudflare_dns_record.front_validation[each.key].name]
}

# One policy a longest hold: the origin's own for everything it caches, the media's for the public files.
resource "aws_cloudfront_cache_policy" "kept" {
  for_each = {
    origin = { name = "perfectory-origin-cache-control", comment = "The origin's Cache-Control decides", max = local.contract.cache.max_ttl_seconds }
    media  = { name = "perfectory-media", comment = "A public file, held briefly: it may be closed", max = local.contract.cache.media_ttl_seconds }
  }
  name        = each.value.name
  comment     = each.value.comment
  min_ttl     = local.contract.cache.min_ttl_seconds
  default_ttl = local.contract.cache.default_ttl_seconds
  max_ttl     = each.value.max
  parameters_in_cache_key_and_forwarded_to_origin {
    enable_accept_encoding_brotli = true
    enable_accept_encoding_gzip   = true
    cookies_config {
      cookie_behavior = "none"
    }
    headers_config {
      header_behavior = "whitelist"
      headers {
        items = local.contract.cache.key_headers
      }
    }
    query_strings_config {
      query_string_behavior = length(local.query_keys) > 0 ? "whitelist" : "none"
      dynamic "query_strings" {
        for_each = length(local.query_keys) > 0 ? [local.query_keys] : []
        content {
          items = query_strings.value
        }
      }
    }
  }
}

moved {
  from = aws_cloudfront_cache_policy.origin
  to   = aws_cloudfront_cache_policy.kept["origin"]
}

# What a caching door forwards beyond its cache key (W139b; r2-connections visitor_rate_limit): the visitor's address,
# which CloudFront adds, so the Workers count each visitor and not CloudFront, and our load test's token header. Neither
# is in the cache key: every visitor shares one copy.
resource "aws_cloudfront_origin_request_policy" "visitor" {
  name    = "perfectory-visitor-address"
  comment = "The visitor's address and the load-test token to the Workers (W139b)"
  cookies_config {
    cookie_behavior = "none"
  }
  headers_config {
    header_behavior = "whitelist"
    headers {
      items = [local.r2.visitor_rate_limit.viewer_address_header, local.r2.visitor_rate_limit.load_token_header]
    }
  }
  query_strings_config {
    query_string_behavior = "none"
  }
}

data "aws_cloudfront_cache_policy" "disabled" {
  name = "Managed-CachingDisabled"
}

data "aws_cloudfront_origin_request_policy" "all_viewer_except_host" {
  name = "Managed-AllViewerExceptHostHeader"
}

# Every header that front.js, which runs first, left: the named ones, more than the ten a policy may name. The visitor's
# address is CloudFront's own.
resource "aws_cloudfront_origin_request_policy" "service" {
  name    = "perfectory-service"
  comment = "What front.js leaves of a request, and the visitor's address, to our services"
  cookies_config {
    cookie_behavior = "none"
  }
  headers_config {
    header_behavior = "allViewerAndWhitelistCloudFront"
    headers {
      items = [local.r2.visitor_rate_limit.viewer_address_header]
    }
  }
  query_strings_config {
    query_string_behavior = "all"
  }
}

# For an answer of a service that is kept for every visitor: nothing a visitor sent but the Host, which the load balancer
# goes by, so that no one's key, token or query makes a refusal the others are then given.
resource "aws_cloudfront_origin_request_policy" "kept_service" {
  name    = "perfectory-kept-service"
  comment = "The host and the visitor's address to our services, for an answer kept for all"
  cookies_config {
    cookie_behavior = "none"
  }
  headers_config {
    header_behavior = "whitelist"
    headers {
      items = ["Host", local.r2.visitor_rate_limit.viewer_address_header]
    }
  }
  query_strings_config {
    query_string_behavior = "none"
  }
}

# What is closed now (contract closing). Its keys are a person's words, not this stack's: none is declared here. Made anew it
# would be empty, and open what is closed.
resource "aws_cloudfront_key_value_store" "closed" {
  name    = local.contract.closing.store
  comment = "What a person closed, by name: why, and until when"
  lifecycle {
    prevent_destroy = true
  }
}

resource "aws_cloudfront_function" "front" {
  for_each                     = local.front_functions
  name                         = "perfectory-front-${each.key}"
  comment                      = each.key == each.value.front ? "Says what is closed" : "Says what is closed, and hands our services the named headers alone"
  runtime                      = "cloudfront-js-2.0"
  key_value_store_associations = [aws_cloudfront_key_value_store.closed.arn]
  code                         = local.front_code[each.key]
  lifecycle {
    precondition {
      condition     = length(split(local.front_tag, local.front_source)) == 2
      error_message = "front.js declares what it is told exactly once, as the line this stack writes over."
    }
    precondition {
      condition     = length(base64encode(local.front_code[each.key])) * 3 / 4 <= 10240
      error_message = "A CloudFront function holds 10 KB (CloudFront quotas; not adjustable)."
    }
  }
}

module "doors" {
  source = "../doors"
}

data "aws_lb" "door" {
  region = local.platform.region
  name   = "${local.platform.tags.project}-door"
}

# CloudFront's own way into the VPC: the load balancer has no address on the internet.
resource "aws_cloudfront_vpc_origin" "door" {
  vpc_origin_endpoint_config {
    name                   = data.aws_lb.door.name
    arn                    = data.aws_lb.door.arn
    http_port              = 80
    https_port             = 443
    origin_protocol_policy = local.contract.origin.protocol
    origin_ssl_protocols {
      items    = [local.contract.origin.tls]
      quantity = 1
    }
  }
}

# Server-Timing names the PoP and whether the edge held the answer: what the verification reads. The two security headers
# are for the API's answers. The web sends its own HSTS, which stays (override false); ours covers its one hostname alone.
resource "aws_cloudfront_response_headers_policy" "timing" {
  name    = "perfectory-server-timing"
  comment = "Server-Timing, HSTS and nosniff on every answer"
  server_timing_headers_config {
    enabled       = true
    sampling_rate = 100
  }
  security_headers_config {
    content_type_options {
      override = true
    }
    strict_transport_security {
      access_control_max_age_sec = 31536000
      override                   = false
    }
  }
}

# The store lets this account's distributions read it (infra/aws-ci-root kept-static.tf), by the signature of this control.
resource "aws_cloudfront_origin_access_control" "kept_static" {
  name                              = local.kept_static.bucket
  description                       = "The web's static files of the releases a window may still have open"
  origin_access_control_origin_type = "s3"
  signing_behavior                  = "always"
  signing_protocol                  = "sigv4"
}

resource "aws_cloudfront_distribution" "front" {
  for_each        = local.fronts
  enabled         = true
  comment         = "${each.key} front"
  aliases         = [each.value.public_hostname]
  http_version    = "http2and3"
  is_ipv6_enabled = true
  price_class     = local.contract.price_class

  # One origin per door of this front: its Worker on its origin hostname.
  dynamic "origin" {
    for_each = { for name, door in local.doors : name => door if door.front == each.key }
    content {
      origin_id   = origin.key
      domain_name = origin.value.origin_hostname
      custom_origin_config {
        http_port                = 80
        https_port               = 443
        origin_protocol_policy   = local.contract.origin.protocol
        origin_ssl_protocols     = [local.contract.origin.tls]
        origin_keepalive_timeout = local.contract.origin.keepalive_timeout_seconds
        origin_read_timeout      = origin.value.read_timeout
      }
    }
  }

  # Photos at the edge: a photo host's door again as a second origin that asks for every contract format
  # (photos.tf photo_accept; CloudFront overwrites the viewer's Accept with it), used only by /cdn-cgi/image/*,
  # so the URL's format= decides and the cache key needs no Accept.
  dynamic "origin" {
    for_each = { for name, door in local.doors : "${name}-photos" => door if door.front == each.key && contains(local.photo_hosts, door.origin_hostname) }
    content {
      origin_id   = origin.key
      domain_name = origin.value.origin_hostname
      custom_header {
        name  = "Accept"
        value = local.photo_accept
      }
      custom_origin_config {
        http_port                = 80
        https_port               = 443
        origin_protocol_policy   = local.contract.origin.protocol
        origin_ssl_protocols     = [local.contract.origin.tls]
        origin_keepalive_timeout = local.contract.origin.keepalive_timeout_seconds
        origin_read_timeout      = origin.value.read_timeout
      }
    }
  }

  # Our services by the load balancer inside the VPC (infra/aws load-balancer.tf), which waits longer than this does.
  dynamic "origin" {
    for_each = anytrue([for service in local.balanced : service.front == each.key]) ? [aws_cloudfront_vpc_origin.door.id] : []
    content {
      origin_id   = "load-balancer"
      domain_name = data.aws_lb.door.dns_name
      vpc_origin_config {
        vpc_origin_id            = origin.value
        origin_keepalive_timeout = local.contract.origin.keepalive_timeout_seconds
        origin_read_timeout      = local.contract.load_balancer.read_timeout_seconds
      }
    }
  }

  # One short try of the store: the web is asked next.
  dynamic "origin" {
    for_each = [for name, kept in local.kept_static_fronts : kept if name == each.key]
    content {
      origin_id                = local.kept_static_store
      domain_name              = "${origin.value.bucket}.s3.${local.platform.region}.amazonaws.com"
      origin_access_control_id = aws_cloudfront_origin_access_control.kept_static.id
      connection_attempts      = 1
      connection_timeout       = 2
    }
  }

  dynamic "origin_group" {
    for_each = [for name, kept in local.kept_static_fronts : kept if name == each.key]
    content {
      origin_id = "kept-static"
      failover_criteria {
        status_codes = [403, 404, 500, 502, 503, 504]
      }
      member {
        origin_id = local.kept_static_store
      }
      member {
        origin_id = each.value.default_door
      }
    }
  }

  # The default door answers every path no behaviour names (the API edge answers 404 to an unknown one).
  default_cache_behavior {
    target_origin_id           = each.value.default_door
    viewer_protocol_policy     = each.value.http
    compress                   = true
    allowed_methods            = local.doors[each.value.default_door].caching == "origin" ? ["GET", "HEAD", "OPTIONS"] : local.every_method
    cached_methods             = local.doors[each.value.default_door].caching == "origin" ? ["GET", "HEAD", "OPTIONS"] : ["GET", "HEAD"]
    cache_policy_id            = local.doors[each.value.default_door].caching == "origin" ? aws_cloudfront_cache_policy.kept["origin"].id : data.aws_cloudfront_cache_policy.disabled.id
    origin_request_policy_id   = local.doors[each.value.default_door].caching == "origin" ? aws_cloudfront_origin_request_policy.visitor.id : data.aws_cloudfront_origin_request_policy.all_viewer_except_host.id
    response_headers_policy_id = aws_cloudfront_response_headers_policy.timing.id
    function_association {
      event_type   = "viewer-request"
      function_arn = aws_cloudfront_function.front[each.key].arn
    }
  }

  # cache none: a customer's listing photo is never kept here: Cloudflare keeps it
  # and its purge removes it when no published listing names it any longer (aws-platform listing_api.photo_purge).
  # cache origin: the origin's Cache-Control decides (the files). pass-through: every method, header and query
  # reaches the Worker and nothing is kept (the edit store). balanced: to our services, with the headers named for them (front.js),
  # the visitor's Host among them, which the load balancer's certificate and rules are for. kept: to our services too, an answer
  # that never changes, kept as its Cache-Control says (../doors reads which from the public documents).
  dynamic "ordered_cache_behavior" {
    for_each = local.behaviours[each.key]
    content {
      path_pattern               = ordered_cache_behavior.value.path
      target_origin_id           = ordered_cache_behavior.value.origin
      viewer_protocol_policy     = each.value.http
      compress                   = true
      allowed_methods            = contains(["pass-through", "balanced"], ordered_cache_behavior.value.cache) ? local.every_method : contains(["origin", "kept"], ordered_cache_behavior.value.cache) ? ["GET", "HEAD", "OPTIONS"] : ["GET", "HEAD"]
      cached_methods             = contains(["origin", "kept"], ordered_cache_behavior.value.cache) ? ["GET", "HEAD", "OPTIONS"] : ["GET", "HEAD"]
      cache_policy_id            = contains(["origin", "kept"], ordered_cache_behavior.value.cache) ? aws_cloudfront_cache_policy.kept[contains(local.media_paths, ordered_cache_behavior.value.path) ? "media" : "origin"].id : data.aws_cloudfront_cache_policy.disabled.id
      origin_request_policy_id   = ordered_cache_behavior.value.cache == "origin" ? aws_cloudfront_origin_request_policy.visitor.id : ordered_cache_behavior.value.cache == "pass-through" ? data.aws_cloudfront_origin_request_policy.all_viewer_except_host.id : ordered_cache_behavior.value.cache == "balanced" ? aws_cloudfront_origin_request_policy.service.id : ordered_cache_behavior.value.cache == "kept" ? aws_cloudfront_origin_request_policy.kept_service.id : null
      response_headers_policy_id = aws_cloudfront_response_headers_policy.timing.id
      dynamic "function_association" {
        for_each = ordered_cache_behavior.value.cache == "balanced" ? [aws_cloudfront_function.front["${each.key}-balanced"].arn] : ordered_cache_behavior.value.cache == "kept" ? [aws_cloudfront_function.front[each.key].arn] : []
        content {
          event_type   = "viewer-request"
          function_arn = function_association.value
        }
      }
    }
  }

  restrictions {
    geo_restriction {
      restriction_type = "none"
    }
  }

  viewer_certificate {
    acm_certificate_arn      = aws_acm_certificate_validation.front[each.key].certificate_arn
    ssl_support_method       = "sni-only"
    minimum_protocol_version = "TLSv1.2_2021"
  }

  lifecycle {
    precondition {
      condition     = alltrue([for door in local.doors : contains(keys(local.fronts), door.front) && contains(["origin", "pass-through"], door.caching)])
      error_message = "Every door names a front of the contract, and its caching is origin or pass-through (config/cdn-front-door.contract.json)."
    }
    precondition {
      condition     = endswith(each.value.public_hostname, ".${each.value.zone}")
      error_message = "A front's hostname is in its zone (the front's zone, else the contract's)."
    }
    precondition {
      condition     = alltrue([for door in local.doors : door.origin_hostname != each.value.public_hostname])
      error_message = "A door's origin is the front's own hostname: CloudFront would ask itself."
    }
    precondition {
      condition     = local.doors[each.value.default_door].front == each.key && length(local.doors[each.value.default_door].paths) == 0
      error_message = "A front's default door is one of its doors and names no paths of its own (it answers every other path)."
    }
  }
}

# Gongzzang's record was its tunnel's (infra/identity-edge): taken as it is and changed in place. One-time: the block and
# its lookup go once the state holds it.
data "cloudflare_dns_records" "gongzzang" {
  zone_id = data.cloudflare_zone.served[local.fronts.gongzzang.zone].zone_id
  name = {
    exact = local.fronts.gongzzang.public_hostname
  }
}

import {
  to = cloudflare_dns_record.front["gongzzang"]
  id = "${data.cloudflare_zone.served[local.fronts.gongzzang.zone].zone_id}/${one(data.cloudflare_dns_records.gongzzang.result).id}"
}

# In gongzzang.app the exact name wins over the zone's wildcard, which serves another site.
resource "cloudflare_dns_record" "front" {
  for_each = local.fronts
  zone_id  = data.cloudflare_zone.served[each.value.zone].zone_id
  name     = each.value.public_hostname
  type     = "CNAME"
  content  = aws_cloudfront_distribution.front[each.key].domain_name
  proxied  = false
  ttl      = 60
  comment  = "${each.key} front: CloudFront"
}

# Visitors meet errors (contract errors_alarm). No action of its own: the account's one rule tells every alarm.
resource "aws_cloudwatch_metric_alarm" "front_errors" {
  for_each            = local.fronts
  alarm_name          = "perfectory-front-${each.key}-errors"
  alarm_description   = "More than ${local.contract.errors_alarm.over_percent}% of what ${each.value.public_hostname} answered was a 5xx, ${local.contract.errors_alarm.minutes} minutes running. The edge probe's alarms and the Workers' logs name the service."
  namespace           = "AWS/CloudFront"
  metric_name         = "5xxErrorRate"
  dimensions          = { DistributionId = aws_cloudfront_distribution.front[each.key].id, Region = "Global" }
  statistic           = "Average"
  period              = 60
  evaluation_periods  = local.contract.errors_alarm.minutes
  datapoints_to_alarm = local.contract.errors_alarm.minutes
  threshold           = local.contract.errors_alarm.over_percent
  comparison_operator = "GreaterThanThreshold"
  treat_missing_data  = "notBreaching"
}

# Traffic that would cost too much if it went on (contract cost_alarm), told as the errors above are.
resource "aws_cloudwatch_metric_alarm" "front_cost" {
  for_each            = local.fronts
  alarm_name          = "perfectory-front-${each.key}-cost"
  alarm_description   = "What ${each.value.public_hostname} answered in an hour costs over ${local.contract.cost_alarm.usd_a_day} USD a day if it goes on, the free tier aside. Cloudflare's analytics name the paths and the visitors."
  threshold           = local.contract.cost_alarm.usd_a_day
  comparison_operator = "GreaterThanThreshold"
  evaluation_periods  = 1
  treat_missing_data  = "notBreaching"
  metric_query {
    id          = "usd"
    label       = "USD a day"
    expression  = "24 * (requests * ${local.contract.cost_alarm.usd_per_million_requests} / 1000000 + bytes * ${local.contract.cost_alarm.usd_per_gb} / 1000000000)"
    return_data = true
  }
  dynamic "metric_query" {
    for_each = { requests = "Requests", bytes = "BytesDownloaded" }
    content {
      id = metric_query.key
      metric {
        namespace   = "AWS/CloudFront"
        metric_name = metric_query.value
        dimensions  = { DistributionId = aws_cloudfront_distribution.front[each.key].id, Region = "Global" }
        stat        = "Sum"
        period      = 3600
      }
    }
  }
}

resource "aws_budgets_budget" "free_tier" {
  name         = local.contract.budget.name
  budget_type  = "COST"
  limit_amount = local.contract.budget.limit_usd
  limit_unit   = "USD"
  time_unit    = "MONTHLY"

  # The front door's own spend; the data jobs' spend has the account budget (infra/aws).
  cost_filter {
    name   = "Service"
    values = [local.contract.budget.service]
  }

  notification {
    comparison_operator       = "GREATER_THAN"
    notification_type         = "ACTUAL"
    threshold                 = tonumber(local.contract.budget.actual_over_usd)
    threshold_type            = "ABSOLUTE_VALUE"
    subscriber_sns_topic_arns = [local.alarm_topic]
  }

  notification {
    comparison_operator       = "GREATER_THAN"
    notification_type         = "FORECASTED"
    threshold                 = local.contract.budget.forecast_over_percent
    threshold_type            = "PERCENTAGE"
    subscriber_sns_topic_arns = [local.alarm_topic]
  }
}

# Names only, no secret: aws-stack.py keeps outputs out of the log, and the verification connects to them by name.
output "distributions" {
  value = { for name, distribution in aws_cloudfront_distribution.front : name => distribution.domain_name }
}
