# A photo's display sizes are made at the edge when it is viewed (root ADR-0634): Cloudflare's image
# transformations on the zone of the photo hosts, from the stored original. Three things, all read from
# the R2 connection contract's parcel_media.display (generated from definitions/platform.definition.json)
# and never copied here:
# - transformations on for the zone (they are off by default);
# - the sources a transformation may read: the photo hosts only (the front door's origin of the catalog
#   door and the parcel gateway's preview host), not every host of the zone, which is the default;
# - one WAF custom rule that lets /cdn-cgi/image/ through only with the contract's options (each width
#   with each format whose limit allows it, fit scale-down) on a stored photo's relative path, on a photo
#   host. Each width is a unique transformation (https://developers.cloudflare.com/images/pricing/), and
#   a URL is anyone's to write, so the cap is the edge's, not only the web's URL builder's: a month's
#   unique transformations stay at most the originals viewed that month times the widths.
# Applied with the front door by scripts/deploy/edge_settings.py with the account token (it holds Zone
# Settings, Zone WAF and Images edit; coordinator 2026-12-02).

locals {
  display = local.r2.parcel_media.display
  # The hosts a viewer's photo request reaches Cloudflare on: CloudFront's origin for the catalog door,
  # and the preview gateway's own host.
  photo_hosts = sort(distinct([
    local.contract.doors.catalog.origin_hostname,
    local.r2.parcel_by_pnu_gateway.section_packs.preview_worker.public_hostname,
  ]))
  # The option prefixes the web's URL builder writes (photo-src.ts, held to the contract by its test).
  photo_option_prefixes = sort(flatten([
    for format in local.display.formats : [
      for width in local.display.widths :
      "/cdn-cgi/image/width=${width},fit=${local.display.fit},format=${format.format}/media/display/sha256/"
      if width <= try(format.max_width, width)
    ]
  ]))
  # The longest path a stored photo's transformation has: a prefix, the 64-hex hash, and an extension of
  # at most four letters with its dot.
  photo_path_max = max([for prefix in local.photo_option_prefixes : length(prefix)]...) + 64 + 5
  # Block a transformation request unless it is on a photo host, its raw path starts with one of the
  # prefixes above and is no longer than a photo's, and it has no query, no `..` and no percent-encoding:
  # the source part is then a stored photo's own key or nothing the gateway serves, so no URL makes a
  # second unique transformation of a photo. A request elsewhere in the zone, an absolute source URL, or
  # another option string is refused. Regex (`matches`) needs a Business plan; these operators are on
  # every plan (https://developers.cloudflare.com/ruleset-engine/rules-language/operators/).
  photo_width_rule = format(
    join(" ", [
      "(starts_with(http.request.uri.path, \"/cdn-cgi/image/\") or starts_with(raw.http.request.uri.path, \"/cdn-cgi/image/\"))",
      "and not (http.host in {%s} and (%s) and raw.http.request.uri.query eq \"\"",
      "and not (raw.http.request.uri.path contains \"..\") and not (raw.http.request.uri.path contains \"%%\")",
      "and len(raw.http.request.uri.path) le %d)",
    ]),
    join(" ", [for host in local.photo_hosts : "\"${host}\""]),
    join(" or ", [for prefix in local.photo_option_prefixes : "starts_with(raw.http.request.uri.path, \"${prefix}\")"]),
    local.photo_path_max,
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
  description = "Only the contract's photo widths and formats pass /cdn-cgi/image/ (root ADR-0634)."
  kind        = "zone"
  phase       = "http_request_firewall_custom"
  rules = [{
    ref         = "photo_widths"
    description = "A transformation that is not one of parcel_media.display's option prefixes on a photo host (root ADR-0634)."
    expression  = local.photo_width_rule
    action      = "block"
    enabled     = true
  }]
}

output "photo_option_prefixes" {
  description = "The /cdn-cgi/image/ option prefixes the WAF rule lets through (root ADR-0634)."
  value       = local.photo_option_prefixes
}
