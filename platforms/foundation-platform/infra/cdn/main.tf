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
  required_version = "1.13.11"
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

variable "workers_subdomain" {
  description = "The Cloudflare account's workers.dev subdomain, read from the API at apply time (the preview's origin)."
  type        = string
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
  # The budget tells the platform's alarm topic, which AWS Chatbot carries to Slack;
  # the topic lets budgets.amazonaws.com publish for this account (infra/aws).
  alarm_topic = "arn:aws:sns:${local.platform.region}:${local.platform.account.id}:${local.platform.alarms.topic}"
  doors = {
    for name, door in local.contract.doors : name => {
      # A top-level gateway block, or a dotted path one level into one (`by_pnu_lanes.<lane>`).
      public_hostname = try(door.public_hostname, local.r2[door.gateway].public_hostname, local.r2[split(".", door.gateway)[0]][split(".", door.gateway)[1]].public_hostname)
      origin_hostname = try(door.origin_hostname, "${door.workers_dev_worker}.${var.workers_subdomain}.workers.dev")
      answered_by     = door.answered_by
      caching         = door.caching
      # The zone that holds its public hostname: the contract's zone unless the door names its own.
      zone = try(door.zone, local.contract.zone)
    }
  }
  # Only a door switched to CloudFront has its public name pointed at the distribution.
  switched     = { for name, door in local.doors : name => door if door.answered_by == "cloudfront" }
  every_method = ["GET", "HEAD", "OPTIONS", "PUT", "POST", "PATCH", "DELETE"]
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

# Each zone a door's public hostname is in: its ACM validation record and its CNAME go there.
data "cloudflare_zone" "door" {
  for_each = toset([for door in local.doors : door.zone])
  filter = {
    name = each.key
  }
}

resource "aws_acm_certificate" "door" {
  for_each          = local.doors
  domain_name       = each.value.public_hostname
  validation_method = "DNS"
  lifecycle {
    create_before_destroy = true
  }
}

# One validation name per certificate (one hostname each), DNS-only: ACM must see the record itself.
resource "cloudflare_dns_record" "validation" {
  for_each = local.doors
  zone_id  = data.cloudflare_zone.door[each.value.zone].zone_id
  name     = trimsuffix(one(aws_acm_certificate.door[each.key].domain_validation_options).resource_record_name, ".")
  type     = one(aws_acm_certificate.door[each.key].domain_validation_options).resource_record_type
  content  = trimsuffix(one(aws_acm_certificate.door[each.key].domain_validation_options).resource_record_value, ".")
  proxied  = false
  ttl      = 60
  comment  = "ACM validation of the ${each.key} front door"
}

resource "aws_acm_certificate_validation" "door" {
  for_each                = local.doors
  certificate_arn         = aws_acm_certificate.door[each.key].arn
  validation_record_fqdns = [cloudflare_dns_record.validation[each.key].name]
}

resource "aws_cloudfront_cache_policy" "origin" {
  name        = "perfectory-origin-cache-control"
  comment     = "The origin's Cache-Control decides"
  min_ttl     = local.contract.cache.min_ttl_seconds
  default_ttl = local.contract.cache.default_ttl_seconds
  max_ttl     = local.contract.cache.max_ttl_seconds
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
      query_string_behavior = "none"
    }
  }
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

# Server-Timing names the PoP and whether the edge held the answer: what the verification reads.
resource "aws_cloudfront_response_headers_policy" "timing" {
  name    = "perfectory-server-timing"
  comment = "Server-Timing on every answer"
  server_timing_headers_config {
    enabled       = true
    sampling_rate = 100
  }
}

resource "aws_cloudfront_distribution" "door" {
  for_each        = local.doors
  enabled         = true
  comment         = "${each.key} front door"
  aliases         = [each.value.public_hostname]
  http_version    = "http2and3"
  is_ipv6_enabled = true
  price_class     = local.contract.price_class

  origin {
    origin_id   = "cloudflare"
    domain_name = each.value.origin_hostname
    custom_origin_config {
      http_port                = 80
      https_port               = 443
      origin_protocol_policy   = local.contract.origin.protocol
      origin_ssl_protocols     = [local.contract.origin.tls]
      origin_keepalive_timeout = local.contract.origin.keepalive_timeout_seconds
      origin_read_timeout      = local.contract.origin.read_timeout_seconds
    }
  }

  # Photos at the edge: the same host as a second origin that asks for every contract
  # format (photos.tf photo_accept; CloudFront overwrites the viewer's Accept with it), used only by
  # /cdn-cgi/image/* below, so the URL's format= decides and the cache key needs no Accept.
  dynamic "origin" {
    for_each = contains(local.photo_hosts, each.value.origin_hostname) ? ["cloudflare-photos"] : []
    content {
      origin_id   = origin.value
      domain_name = each.value.origin_hostname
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
        origin_read_timeout      = local.contract.origin.read_timeout_seconds
      }
    }
  }

  default_cache_behavior {
    target_origin_id           = "cloudflare"
    viewer_protocol_policy     = "redirect-to-https"
    compress                   = true
    allowed_methods            = each.value.caching == "origin" ? ["GET", "HEAD", "OPTIONS"] : local.every_method
    cached_methods             = each.value.caching == "origin" ? ["GET", "HEAD", "OPTIONS"] : ["GET", "HEAD"]
    cache_policy_id            = each.value.caching == "origin" ? aws_cloudfront_cache_policy.origin.id : data.aws_cloudfront_cache_policy.disabled.id
    origin_request_policy_id   = each.value.caching == "origin" ? aws_cloudfront_origin_request_policy.visitor.id : data.aws_cloudfront_origin_request_policy.all_viewer_except_host.id
    response_headers_policy_id = aws_cloudfront_response_headers_policy.timing.id
  }

  # A pass-through door still caches the build's content-hashed assets.
  dynamic "ordered_cache_behavior" {
    for_each = each.value.caching == "pass-through" ? ["/_next/static/*"] : []
    content {
      path_pattern               = ordered_cache_behavior.value
      target_origin_id           = "cloudflare"
      viewer_protocol_policy     = "redirect-to-https"
      compress                   = true
      allowed_methods            = ["GET", "HEAD"]
      cached_methods             = ["GET", "HEAD"]
      cache_policy_id            = aws_cloudfront_cache_policy.origin.id
      response_headers_policy_id = aws_cloudfront_response_headers_policy.timing.id
    }
  }

  # A customer's listing photo, original and display sizes, is never kept here: Cloudflare keeps it and its purge
  # removes it when no published listing names it any longer (aws-platform listing_api.photo_purge). Before
  # /cdn-cgi/image/*, as CloudFront takes the first behaviour that matches.
  dynamic "ordered_cache_behavior" {
    for_each = contains(local.photo_hosts, each.value.origin_hostname) ? local.marked_photo_paths : {}
    content {
      path_pattern               = ordered_cache_behavior.key
      target_origin_id           = ordered_cache_behavior.value
      viewer_protocol_policy     = "redirect-to-https"
      compress                   = true
      allowed_methods            = ["GET", "HEAD"]
      cached_methods             = ["GET", "HEAD"]
      cache_policy_id            = data.aws_cloudfront_cache_policy.disabled.id
      response_headers_policy_id = aws_cloudfront_response_headers_policy.timing.id
    }
  }

  dynamic "ordered_cache_behavior" {
    for_each = contains(local.photo_hosts, each.value.origin_hostname) ? [local.photo_path_pattern] : []
    content {
      path_pattern               = ordered_cache_behavior.value
      target_origin_id           = "cloudflare-photos"
      viewer_protocol_policy     = "redirect-to-https"
      compress                   = true
      allowed_methods            = ["GET", "HEAD"]
      cached_methods             = ["GET", "HEAD"]
      cache_policy_id            = aws_cloudfront_cache_policy.origin.id
      response_headers_policy_id = aws_cloudfront_response_headers_policy.timing.id
    }
  }

  restrictions {
    geo_restriction {
      restriction_type = "none"
    }
  }

  viewer_certificate {
    acm_certificate_arn      = aws_acm_certificate_validation.door[each.key].certificate_arn
    ssl_support_method       = "sni-only"
    minimum_protocol_version = "TLSv1.2_2021"
  }

  lifecycle {
    precondition {
      condition     = contains(["cloudflare", "cloudfront"], each.value.answered_by) && contains(["origin", "pass-through"], each.value.caching)
      error_message = "answered_by is cloudflare or cloudfront, caching is origin or pass-through (config/cdn-front-door.contract.json)."
    }
    precondition {
      condition     = endswith(each.value.public_hostname, ".${each.value.zone}")
      error_message = "A door's public hostname is in its zone (the door's zone, else the contract's)."
    }
    precondition {
      condition     = each.value.origin_hostname != each.value.public_hostname
      error_message = "A door's origin is its public hostname: once switched, CloudFront would ask itself."
    }
  }
}

# The switch (contract answered_by = cloudfront). Rollback: set it back to cloudflare; the Worker deploy
# takes the hostname back as a custom domain first and this record leaves the state.
resource "cloudflare_dns_record" "door" {
  for_each = local.switched
  zone_id  = data.cloudflare_zone.door[each.value.zone].zone_id
  name     = each.value.public_hostname
  type     = "CNAME"
  content  = aws_cloudfront_distribution.door[each.key].domain_name
  proxied  = false
  ttl      = 60
  comment  = "${each.key} front door: CloudFront"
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
  value = { for name, distribution in aws_cloudfront_distribution.door : name => distribution.domain_name }
}
