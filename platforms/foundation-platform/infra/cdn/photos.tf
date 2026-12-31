# A photo's display sizes are made at the edge when it is viewed: Cloudflare's image
# transformations on the zone of the photo hosts, from the stored original. Three things, all read from
# the R2 connection contract's parcel_media.display (generated from jobs/platform.definition.json)
# and never copied here:
# - transformations on for the zone (they are off by default);
# - the sources a transformation may read: the photo hosts only (the front door's origin of the catalog
#   door and the parcel gateway's preview host), not every host of the zone, which is the default;
# - one WAF custom rule that lets /cdn-cgi/image/ through only with the contract's options (each width
#   with each format whose limit allows it, fit scale-down) on a stored photo's relative path, on a photo
#   host. Each width is a unique transformation (https://developers.cloudflare.com/images/pricing/), and
#   a URL is anyone's to write, so the cap is the edge's, not only the web's URL builder's: a month's
#   unique transformations stay at most the originals viewed that month times the widths.
# Applied with the front door by .github/workflows/cloudflare-apply.yml with the edge apply token
# perfectory-ci-edge-apply (Zone Settings Edit and Zone WAF Edit).

locals {
  display = local.r2.parcel_media.display
  # What the front door asks a photo origin for on /cdn-cgi/image/*: every format the contract lists.
  # Cloudflare encodes format=webp/avif only when the request's Accept allows it, and the front door's
  # cache key has no Accept, so the URL's format= must decide (coordinator 2026-12-02, option b).
  photo_accept = join(",", [for each in local.display.formats : "image/${each.format}"])
  # The front door's behaviour that sends a photo request to that origin (main.tf), and what invalidates it.
  photo_path_pattern = "/cdn-cgi/image/*"
  # A customer's listing photo's path, its display sizes alone (the gateway makes them): never cached by CloudFront.
  marked_photo_path = "/${local.r2.parcel_media.marked.sized_prefix}*"
  # The hosts a viewer's photo request reaches Cloudflare on: CloudFront's origin for the catalog door,
  # and the preview gateway's own host.
  photo_hosts = sort(distinct([
    local.contract.doors.catalog.origin_hostname,
    local.r2.parcel_by_pnu_gateway.section_packs.preview_worker.public_hostname,
  ]))
  # The option prefixes the web's URL builder writes (photo-src.ts, held to the contract by its test), on the shared
  # store's photos.
  photo_option_prefixes = sort(flatten([
    for format in local.display.formats : [
      for width in local.display.widths :
      "/cdn-cgi/image/width=${width},fit=${local.display.fit},format=${format.format},metadata=${local.display.metadata}/media/display/sha256/"
      if width <= try(format.max_width, width)
    ]
  ]))
  # A stored photo's transformation path, exactly: an option prefix, the 64-hex hash, a dot and one of the
  # stored formats the edge transforms. One clause per prefix, its length between the shortest and the longest
  # extension's (4 and 5: no length between them is missing), so no character can be added to or taken from the
  # source part of an allowed path. One clause per prefix, not per length: the rule stays well inside Cloudflare's
  # 4,096 characters of an expression.
  photo_extensions        = [for format in local.display.source_formats : ".${format}"]
  photo_extension_lengths = [for extension in local.photo_extensions : length(extension)]
  photo_path_clauses = [
    for prefix in local.photo_option_prefixes :
    "(starts_with(raw.http.request.uri.path, \"${prefix}\") and len(raw.http.request.uri.path) ge ${length(prefix) + 64 + min(local.photo_extension_lengths...)} and len(raw.http.request.uri.path) le ${length(prefix) + 64 + max(local.photo_extension_lengths...)})"
  ]
  # Block a transformation request unless it is on a photo host, its raw path is one of the clauses above
  # and ends with a stored format, and it has no query and none of `..`, `//`, `\`, `:` or a percent-encoding:
  # its source part is then a stored photo's own key, or a key the gateway does not have, so no URL makes
  # a second unique transformation of a photo. A request elsewhere in the zone, an absolute source URL, or
  # another option string is refused. Regex (`matches`) needs a Business plan; these operators and
  # functions are on every plan (https://developers.cloudflare.com/ruleset-engine/rules-language/operators/,
  # .../functions/).
  photo_width_rule = format(
    join(" ", [
      "(starts_with(http.request.uri.path, \"/cdn-cgi/image/\") or starts_with(raw.http.request.uri.path, \"/cdn-cgi/image/\"))",
      "and not (http.host in {%s} and (%s) and (%s) and raw.http.request.uri.query eq \"\"",
      "and not (raw.http.request.uri.path contains \"..\") and not (raw.http.request.uri.path contains \"//\")",
      "and not (raw.http.request.uri.path contains \"\\\\\") and not (raw.http.request.uri.path contains \":\")",
      "and not (raw.http.request.uri.path contains \"%%\"))",
    ]),
    join(" ", [for host in local.photo_hosts : "\"${host}\""]),
    join(" or ", local.photo_path_clauses),
    join(" or ", [for extension in local.photo_extensions : "ends_with(raw.http.request.uri.path, \"${extension}\")"]),
  )
}

resource "cloudflare_zone_setting" "photo_transformations" {
  zone_id    = data.cloudflare_zone.front.zone_id
  setting_id = "transformations"
  value      = "on"
}

resource "cloudflare_zone_setting" "photo_transformation_sources" {
  zone_id    = data.cloudflare_zone.front.zone_id
  setting_id = "transformations_allowed_origins"
  value      = join(",", local.photo_hosts)
}

resource "cloudflare_ruleset" "photo_widths" {
  zone_id     = data.cloudflare_zone.front.zone_id
  name        = "photo transformation widths"
  description = "Only the contract's photo widths and formats pass /cdn-cgi/image/; the web's and the issuer's origins answer their fronts."
  kind        = "zone"
  phase       = "http_request_firewall_custom"
  rules = [{
    ref         = "photo_widths"
    description = "A transformation that is not one of parcel_media.display's option prefixes on a photo host."
    expression  = local.photo_width_rule
    action      = "block"
    enabled     = true
    }, {
    ref         = "gongzzang_origin"
    description = "The product web's and the issuer's origins answer their fronts."
    expression  = "(http.host in {\"${local.doors.gongzzang.origin_hostname}\" \"${local.doors.accounts.origin_hostname}\"} and ip.src.asnum ne ${local.r2.visitor_rate_limit.viewer_address_asn})"
    action      = "block"
    enabled     = true
  }]
}

output "photo_option_prefixes" {
  description = "The /cdn-cgi/image/ option prefixes the WAF rule lets through."
  value       = local.photo_option_prefixes
}

# A change to what the photo path asks its origin for (its Accept, its cache policy), to the addresses photos are
# served at or to the files the parcel gateway serves (originals.json, documents.json) leaves CloudFront answering from what it cached before, up to the policy's max TTL: after #1887 every
# format= kept its old JPEG. So the change invalidates the photos' paths once, after the distribution has deployed it (wait_for_deployment), in this apply.
# OpenTofu has no CloudFront invalidation: the AWS provider's is a Terraform `action`, which OpenTofu does not
# run (https://github.com/opentofu/opentofu/issues/3309). terraform_data is replaced when its triggers change
# (https://opentofu.org/docs/language/resources/terraform-data/) and its creation runs the AWS CLI with the
# apply's own role (perfectory-ci-cloudflare; apply-policy.json grants Create/GetInvalidation).
resource "terraform_data" "photo_invalidation" {
  for_each = toset([for door in local.doors : door.front if contains(local.photo_hosts, door.origin_hostname)])
  input    = aws_cloudfront_distribution.front[each.key].id
  triggers_replace = {
    distribution = aws_cloudfront_distribution.front[each.key].id
    path         = local.photo_path_pattern
    options      = join(" ", local.photo_option_prefixes)
    accept       = local.photo_accept
    cache_policy = aws_cloudfront_cache_policy.kept["media"].etag
    originals    = filesha256("${path.module}/../../services/foundation-by-pnu-gateway/src/originals.json")
    documents    = filesha256("${path.module}/../../services/foundation-by-pnu-gateway/src/documents.json")
  }

  provisioner "local-exec" {
    interpreter = ["bash", "-c"]
    environment = { DISTRIBUTION = self.output, PATTERN = local.photo_path_pattern, FILES = "/media/*" }
    command     = <<-EOT
      set -eu
      id=$(aws cloudfront create-invalidation --distribution-id "$DISTRIBUTION" --paths "$PATTERN" "$FILES" --query Invalidation.Id --output text)
      aws cloudfront wait invalidation-completed --distribution-id "$DISTRIBUTION" --id "$id"
      echo "invalidated $PATTERN and $FILES on $DISTRIBUTION ($id)"
    EOT
  }
}
