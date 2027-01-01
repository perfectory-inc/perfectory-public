# What the front door asks AWS and Cloudflare for: which path each front sends where and how long a copy is kept, the
# web's files of earlier releases, who may ask a transformation or the web's origin, and the alarms. Amazon's real
# provider plans with made-up credentials and no call; Cloudflare's, which has no such door, is a mock.
provider "aws" {
  region                      = "us-east-1"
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

variables {
  state_kms_key_id = "alias/synthetic"
  state_kms_region = "ap-northeast-2"
}

run "the_front_door" {
  command = plan
  plan_options {
    target = [
      aws_cloudfront_distribution.front, aws_cloudfront_cache_policy.kept, aws_cloudfront_origin_request_policy.visitor, aws_cloudfront_response_headers_policy.timing,
      aws_cloudfront_origin_access_control.kept_static, aws_cloudwatch_metric_alarm.front_errors, aws_cloudwatch_metric_alarm.front_cost, aws_budgets_budget.free_tier,
      cloudflare_ruleset.photo_widths, cloudflare_zone_setting.photo_transformations, cloudflare_zone_setting.photo_transformation_sources, cloudflare_zone_setting.browser_cache_ttl,
      cloudflare_zone_setting.page_analytics, terraform_data.photo_invalidation,
    ]
  }
  # Amazon's own policies are found by name, which no override can give an id: an id that is not there is one of them.
  override_data {
    target = data.aws_cloudfront_cache_policy.disabled
  }
  override_data {
    target = data.aws_cloudfront_origin_request_policy.all_viewer_except_host
  }
  override_resource {
    target = aws_acm_certificate.front
    values = { arn = "arn:aws:acm:us-east-1:000000000000:certificate/made", domain_validation_options = [{ domain_name = "made", resource_record_name = "_made.", resource_record_type = "CNAME", resource_record_value = "made." }] }
  }
  override_resource {
    target = aws_acm_certificate_validation.front
    values = { id = "made" }
  }
  override_resource {
    target = aws_cloudfront_cache_policy.kept["origin"]
    values = { id = "kept as origin", etag = "origin-1" }
  }
  override_resource {
    target = aws_cloudfront_cache_policy.kept["media"]
    values = { id = "kept as media", etag = "media-1" }
  }
  override_resource {
    target = aws_cloudfront_origin_request_policy.visitor
    values = { id = "visitor" }
  }
  override_resource {
    target = aws_cloudfront_response_headers_policy.timing
    values = { id = "timing" }
  }
  override_resource {
    target = aws_cloudfront_origin_access_control.kept_static
    values = { id = "signed" }
  }
  override_resource {
    target = aws_cloudfront_distribution.front["api"]
    values = { id = "api-front" }
  }
  override_resource {
    target = aws_cloudfront_distribution.front["gongzzang"]
    values = { id = "gongzzang-front" }
  }

  # In CloudFront's order: the first path that matches answers. A door that keeps nothing passes every method on.
  assert {
    condition = { for name, front in aws_cloudfront_distribution.front : name => [
      for each in concat(front.ordered_cache_behavior, front.default_cache_behavior) : join(" ", [
        try(each.path_pattern, "the rest"), "->", each.target_origin_id, length(each.allowed_methods) == 7 ? "any method" : join(",", sort(each.allowed_methods)),
        coalesce(each.cache_policy_id, "not kept"), coalesce(each.origin_request_policy_id, "-"), each.viewer_protocol_policy, coalesce(each.response_headers_policy_id, "-"),
      ])
      ] } == {
      api = [
        "/media/sized/* -> catalog GET,HEAD not kept - https-only timing",
        "/cdn-cgi/image/* -> catalog-photos GET,HEAD,OPTIONS kept as media visitor https-only timing",
        "/v1/buildings/* -> buildings GET,HEAD,OPTIONS kept as origin visitor https-only timing",
        "/v1/parcels/by-pnu/* -> catalog GET,HEAD,OPTIONS kept as origin visitor https-only timing",
        "/v1/parcels/*/by-pnu/* -> catalog GET,HEAD,OPTIONS kept as origin visitor https-only timing",
        "/v1/parcels/edition -> catalog GET,HEAD,OPTIONS kept as origin visitor https-only timing",
        "/media/* -> catalog GET,HEAD,OPTIONS kept as media visitor https-only timing",
        "/v1/map-edits/* -> map_edits any method not kept - https-only timing",
        "/v1/industrial-complexes/* -> profiles GET,HEAD,OPTIONS kept as origin visitor https-only timing",
        "/v1/tiles/* -> tiles GET,HEAD,OPTIONS kept as origin visitor https-only timing",
        "/v1/unit-prices/* -> unit_prices GET,HEAD,OPTIONS kept as origin visitor https-only timing",
        "the rest -> api any method not kept - https-only timing",
      ]
      gongzzang = [
        "/_next/static/* -> kept-static GET,HEAD,OPTIONS kept as origin visitor redirect-to-https timing",
        "the rest -> gongzzang any method not kept - redirect-to-https timing",
      ]
    }
    error_message = "A path goes elsewhere, is kept longer, or takes another method."
  }
  assert {
    condition     = [data.aws_cloudfront_cache_policy.disabled.name, data.aws_cloudfront_origin_request_policy.all_viewer_except_host.name] == ["Managed-CachingDisabled", "Managed-AllViewerExceptHostHeader"]
    error_message = "What is not kept, or what passes whole, is by another of Amazon's policies."
  }

  # The photos' second origin asks for every format, so the address alone decides; the store is asked once, signed.
  assert {
    condition = { for name, front in aws_cloudfront_distribution.front : name => { for each in front.origin : each.origin_id => join(" ", concat(
      [each.domain_name], [for how in each.custom_origin_config : "${how.origin_protocol_policy} ${join(",", how.origin_ssl_protocols)} ${how.origin_read_timeout}s"],
      [for header in each.custom_header : "${header.name}: ${header.value}"], each.origin_access_control_id == null ? [] : [each.origin_access_control_id, "tries ${each.connection_attempts} of ${each.connection_timeout}s"],
      )) } } == {
      api = {
        api            = "api-origin.perfectory.io https-only TLSv1.2 30s"
        buildings      = "buildings-origin.perfectory.io https-only TLSv1.2 30s"
        catalog        = "catalog-origin.perfectory.io https-only TLSv1.2 30s"
        catalog-photos = "catalog-origin.perfectory.io https-only TLSv1.2 30s Accept: image/avif,image/webp,image/jpeg"
        map_edits      = "map-edits-origin.perfectory.io https-only TLSv1.2 30s"
        profiles       = "profiles-origin.perfectory.io https-only TLSv1.2 30s"
        tiles          = "tiles-origin.perfectory.io https-only TLSv1.2 30s"
        unit_prices    = "unit-prices-origin.perfectory.io https-only TLSv1.2 30s"
      }
      gongzzang = {
        gongzzang         = "gongzzang-origin.perfectory.io https-only TLSv1.2 60s"
        kept-static-store = "${local.platform.gongzzang_app.kept_static.bucket}.s3.ap-northeast-2.amazonaws.com signed tries 1 of 2s"
      }
    }
    error_message = "An origin is another, or is asked another way."
  }
  assert {
    condition     = [aws_cloudfront_origin_access_control.kept_static.origin_access_control_origin_type, aws_cloudfront_origin_access_control.kept_static.signing_behavior, aws_cloudfront_origin_access_control.kept_static.signing_protocol] == ["s3", "always", "sigv4"]
    error_message = "The store is asked unsigned."
  }
  # A missing file, a store that lets the front read nothing, and a store that is down.
  assert {
    condition = { for name, front in aws_cloudfront_distribution.front : name => [for group in front.origin_group : "${group.origin_id}: ${join(" then ", [for each in group.member : each.origin_id])} on ${join(",", sort([for code in group.failover_criteria[0].status_codes : tostring(code)]))}"] } == {
      api       = []
      gongzzang = ["kept-static: kept-static-store then gongzzang on 403,404,500,502,503,504"]
    }
    error_message = "What the store refuses the web does not answer."
  }
  assert {
    condition = { for name, front in aws_cloudfront_distribution.front : name => "${join(",", front.aliases)} ${front.price_class} ${front.restrictions[0].geo_restriction[0].restriction_type} ${front.viewer_certificate[0].minimum_protocol_version} ${front.enabled}" } == {
      api       = "api.perfectory.io PriceClass_200 none TLSv1.2_2021 true"
      gongzzang = "${local.fronts.gongzzang.public_hostname} PriceClass_200 none TLSv1.2_2021 true"
    }
    error_message = "A front answers another name, or by an older TLS."
  }

  # Everyone shares one copy: it is kept by nothing of a visitor's own, and the question carries no cookie and no sign-in.
  assert {
    condition = { for name, each in aws_cloudfront_cache_policy.kept : name => join(" ", flatten([each.min_ttl, each.default_ttl, each.max_ttl, [for asked in each.parameters_in_cache_key_and_forwarded_to_origin : [
      "cookies", asked.cookies_config[0].cookie_behavior, asked.headers_config[0].header_behavior, sort(asked.headers_config[0].headers[0].items), asked.query_strings_config[0].query_string_behavior, sort(asked.query_strings_config[0].query_strings[0].items)]]])) } == {
      media  = "0 0 120 cookies none whitelist Access-Control-Request-Headers Access-Control-Request-Method Origin whitelist schema"
      origin = "0 0 31536000 cookies none whitelist Access-Control-Request-Headers Access-Control-Request-Method Origin whitelist schema"
    }
    error_message = "A copy is kept another time, or by something of a visitor's own."
  }
  assert {
    condition = join(" ", flatten([for asked in [aws_cloudfront_origin_request_policy.visitor] : ["cookies", asked.cookies_config[0].cookie_behavior, asked.headers_config[0].header_behavior, sort(asked.headers_config[0].headers[0].items), "queries", asked.query_strings_config[0].query_string_behavior]])) == (
    "cookies none whitelist CloudFront-Viewer-Address Foundation-Load-Token queries none")
    error_message = "A kept answer is asked for with a cookie or a sign-in, or without the visitor's address."
  }
  assert {
    condition     = [for each in aws_cloudfront_response_headers_policy.timing.security_headers_config : [each.content_type_options[0].override, each.strict_transport_security[0].access_control_max_age_sec >= 31536000, each.strict_transport_security[0].override]] == [[true, true, false]]
    error_message = "An answer leaves without its security headers."
  }

  # The load test's rule is not here while its switch is off (orchestration/tests/test_identity_edge.py).
  assert {
    condition     = [for each in cloudflare_ruleset.photo_widths.rules : "${each.ref}: ${each.action} ${each.enabled}" if each.ref != "identity_load_test"] == ["photo_widths: block true", "gongzzang_origin: block true"]
    error_message = "A rule of the zone is off, or lets pass what it blocked."
  }
  assert {
    condition     = one([for each in cloudflare_ruleset.photo_widths.rules : each.expression if each.ref == "gongzzang_origin"]) == "(http.host eq \"gongzzang-origin.perfectory.io\" and ip.src.asnum ne 16509)"
    error_message = "The web's origin answers others than its front."
  }
  # Each transformation is paid for and its address is anyone's to write: a stored photo's own key alone, whole (64 hex
  # and an extension of 4 or 5), by the widths and formats the web asks for. Cloudflare takes 4,096 characters.
  assert {
    condition = [for rule in cloudflare_ruleset.photo_widths.rules : [for each in regexall("\\(starts_with\\(raw\\.http\\.request\\.uri\\.path, \"/cdn-cgi/image/([^\"]+)/media/display/sha256/\"\\) and len\\(raw\\.http\\.request\\.uri\\.path\\) ge (\\d+) and len\\(raw\\.http\\.request\\.uri\\.path\\) le (\\d+)\\)", rule.expression) :
      "${each[0]} +${each[1] - length("/cdn-cgi/image/${each[0]}/media/display/sha256/")}..${each[2] - length("/cdn-cgi/image/${each[0]}/media/display/sha256/")}"] if rule.ref == "photo_widths"][0] == [
      "width=1920,fit=scale-down,format=webp,metadata=none +68..69",
      "width=400,fit=scale-down,format=avif,metadata=none +68..69",
      "width=400,fit=scale-down,format=jpeg,metadata=none +68..69",
      "width=400,fit=scale-down,format=webp,metadata=none +68..69",
      "width=960,fit=scale-down,format=avif,metadata=none +68..69",
      "width=960,fit=scale-down,format=jpeg,metadata=none +68..69",
      "width=960,fit=scale-down,format=webp,metadata=none +68..69",
    ]
    error_message = "A transformation of another width, format or length passes."
  }
  assert {
    condition = [for rule in cloudflare_ruleset.photo_widths.rules : [length(rule.expression) <= 4096, replace(replace(rule.expression, "/\\(starts_with\\(raw\\.http\\.request\\.uri\\.path, \"[^\"]+/sha256/\"\\) and len\\([a-z.]+\\) ge \\d+ and len\\([a-z.]+\\) le \\d+\\)( or )?/", "A"), "raw.http.request.uri", "RAW")] if rule.ref == "photo_widths"][0] == [true, join(" ", [
      "(starts_with(http.request.uri.path, \"/cdn-cgi/image/\") or starts_with(RAW.path, \"/cdn-cgi/image/\")) and not (http.host in {\"catalog-origin.perfectory.io\" \"catalog-preview.perfectory.io\"} and (AAAAAAA)",
      "and (ends_with(RAW.path, \".jpg\") or ends_with(RAW.path, \".png\") or ends_with(RAW.path, \".gif\") or ends_with(RAW.path, \".webp\")) and RAW.query eq \"\" and not (RAW.path contains \"..\")",
      "and not (RAW.path contains \"//\") and not (RAW.path contains \"\\\\\") and not (RAW.path contains \":\") and not (RAW.path contains \"%\"))",
    ])]
    error_message = "A transformation passes on another host, of another source, or written another way."
  }
  assert {
    condition     = [cloudflare_zone_setting.photo_transformations.value, cloudflare_zone_setting.photo_transformation_sources.value, cloudflare_zone_setting.browser_cache_ttl.value] == ["on", "catalog-origin.perfectory.io,catalog-preview.perfectory.io", 0]
    error_message = "A transformation reads another host, or a browser keeps an answer longer than it says."
  }
  assert {
    condition     = { for zone, each in cloudflare_zone_setting.page_analytics : each.zone_id => "${each.setting_id} ${each.value}" } == { for zone, id in local.platform.ci.cloudflare.zones : id => "rum off" }
    error_message = "Cloudflare writes its own script into a page of a zone."
  }
  assert {
    condition     = jsonencode([keys(terraform_data.photo_invalidation), sort(keys(terraform_data.photo_invalidation["api"].triggers_replace)), terraform_data.photo_invalidation["api"].input, terraform_data.photo_invalidation["api"].triggers_replace.cache_policy]) == jsonencode([["api"], ["accept", "cache_policy", "distribution", "documents", "options", "originals", "path"], "api-front", "media-1"])
    error_message = "A change to the photos leaves the copies made before it."
  }

  # A quiet minute is no error; an hour's traffic is counted as if it went on all day.
  assert {
    condition = { for name, each in aws_cloudwatch_metric_alarm.front_errors : name => "${each.metric_name} of ${each.dimensions.DistributionId} ${each.comparison_operator} ${each.threshold} in ${each.datapoints_to_alarm} of ${each.evaluation_periods} x ${each.period}s, silence ${each.treat_missing_data}" } == {
      for name in keys(local.contract.fronts) : name => "5xxErrorRate of ${name}-front GreaterThanThreshold 5 in 5 of 5 x 60s, silence notBreaching"
    }
    error_message = "A front's errors are told another way."
  }
  assert {
    condition = { for name, each in aws_cloudwatch_metric_alarm.front_cost : name => concat(["${each.comparison_operator} ${each.threshold}, silence ${each.treat_missing_data}"], sort([for query in each.metric_query :
      try("${query.id} = ${query.metric[0].stat} ${query.metric[0].metric_name} of ${query.metric[0].dimensions.DistributionId} in ${query.metric[0].period}s", "${query.id} = ${query.expression}")])) } == {
      for name in keys(local.contract.fronts) : name => [
        "GreaterThanThreshold 5, silence notBreaching", "bytes = Sum BytesDownloaded of ${name}-front in 3600s", "requests = Sum Requests of ${name}-front in 3600s", "usd = 24 * (requests * 1.2 / 1000000 + bytes * 0.12 / 1000000000)",
      ]
    }
    error_message = "A front's cost is told another way."
  }
  # The account's one rule tells every alarm (infra/aws): one with an action of its own would be told twice.
  assert {
    condition     = [for each in concat(values(aws_cloudwatch_metric_alarm.front_errors), values(aws_cloudwatch_metric_alarm.front_cost)) : each.alarm_name if length(coalesce(each.alarm_actions, [])) + length(coalesce(each.ok_actions, [])) > 0] == []
    error_message = "An alarm of a front has an action of its own."
  }
  assert {
    condition = [for each in concat(values(aws_cloudwatch_metric_alarm.front_errors), values(aws_cloudwatch_metric_alarm.front_cost)) : each.alarm_name if !startswith("arn:aws:cloudwatch:us-east-1:*:alarm:${each.alarm_name}",
    trimsuffix(one([for said in jsondecode(file("apply-policy.json")).Statement : said.Resource if said.Sid == "FrontDoorErrorsAlarm"]), "*"))] == []
    error_message = "The role that applies may not write an alarm of a front."
  }
  assert {
    condition = concat([aws_budgets_budget.free_tier.limit_amount, join(",", flatten([for each in aws_budgets_budget.free_tier.cost_filter : each.values]))], sort([for each in aws_budgets_budget.free_tier.notification : "${each.notification_type} ${each.threshold} ${each.threshold_type} ${join(",", [for topic in each.subscriber_sns_topic_arns : replace(topic, local.platform.account.id, "@")])}"])) == [
      "1.00", "Amazon CloudFront", "ACTUAL 0.01 ABSOLUTE_VALUE arn:aws:sns:ap-northeast-2:@:${local.platform.alarms.topic}", "FORECASTED 100 PERCENTAGE arn:aws:sns:ap-northeast-2:@:${local.platform.alarms.topic}",
    ]
    error_message = "The first cent is not told."
  }
}
