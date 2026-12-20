#!/usr/bin/env bash
# Builds the read-only Gongzzang web preview from a git ref and deploys it as the one Cloudflare
# Worker `gongzzang-web-preview` on the free plan. teardown.sh removes it.
#
#   deploy.sh [git-ref]          default origin/main
#
# Needs: git, docker (the build runs in Linux: OpenNext cannot bundle on Windows), node + npx,
# curl, and a wrangler login (`npx wrangler login`) or CLOUDFLARE_API_TOKEN.
# NAVER_MAPS_CLIENT_ID defaults to the value in this checkout's apps/web/.env.local.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
# shellcheck source=common.sh
source "$here/common.sh"
repo=$(git -C "$here" rev-parse --show-toplevel)
# shellcheck source=../../../../tools/container-images.env
source "$repo/tools/container-images.env"
ref=${1:-origin/main}
max_gzip_kib=3072 # the free plan's compressed Worker size limit

if [[ -z "${NAVER_MAPS_CLIENT_ID:-}" && -f "$repo/products/gongzzang/apps/web/.env.local" ]]; then
  NAVER_MAPS_CLIENT_ID=$(sed -n 's/^NAVER_MAPS_CLIENT_ID=//p' "$repo/products/gongzzang/apps/web/.env.local" | tr -d '\r')
fi
: "${NAVER_MAPS_CLIENT_ID:?set NAVER_MAPS_CLIENT_ID (the Naver Maps client id; public, shipped to browsers)}"

node --test "$here/edge-relay.test.mjs" "$here/common.test.mjs" >/dev/null

work=$(mktemp -d)
trap 'rm -rf "$work" "$SCRATCH"' EXIT

# shellcheck disable=SC2034  # read by common.sh's cf_get and preview_origin
CF_TOKEN=$(cf_token)
# shellcheck disable=SC2034  # read by common.sh's cf_get and preview_origin
CF_ACCOUNT=$(cf_account)
# Visitors open the front door's name (CloudFront in Seoul); the app is built for it.
# The workers.dev name stays the door's origin and is checked too.
origin=$(front_door_origin)
workers_dev=$(preview_origin)
commit=$(git -C "$repo" rev-parse --verify "${ref}^{commit}")
echo "preview ${origin} (origin ${workers_dev}) from ${ref} (${commit})"

# The platform's hostnames at that commit: apps/web/lib/platform-hosts.json, generated from the connection and
# front door contracts and never committed (SSOT item 7). The build, the Worker and the manifest below read it.
hosts_json="$work/platform-hosts.json"
python3 "$repo/scripts/catalog/declared_definitions.py" show --root "$repo" --rev "$commit" \
  --path products/gongzzang/apps/web/lib/platform-hosts.json >"$hosts_json"
tiles_host=$(node -e 'process.stdout.write(require(process.argv[1]).public.vector_tile_gateway)' "$hosts_json")
# The preview carries a snapshot of the runtime manifest the tile edge serves, which every tile release
# writes (platform contract vector_tile_gateway.runtime_manifest). Releases are immutable; redeploy when
# the map shows an old one.
manifest_url="https://${tiles_host}/runtime-manifest"

# The preview has no identity, no session store and no Rust API (lib/preview.ts). These values only
# satisfy apps/web/lib/env.ts: reserved .invalid hosts and throwaway random strings, never production.
random() { node -e 'process.stdout.write(require("crypto").randomBytes(32).toString("base64url"))'; }
session_secret=$(random)
internal_auth_secret=$(random)
vars=(
  "NEXT_PUBLIC_GONGZZANG_READ_ONLY_PREVIEW=1"
  "NAVER_MAPS_CLIENT_ID=${NAVER_MAPS_CLIENT_ID}"
  "GONGZZANG_API_URL=https://api.gongzzang-preview.invalid"
  "NEXT_PUBLIC_FOUNDATION_PLATFORM_BASE_URL=${origin}"
  "NEXT_PUBLIC_PARCEL_EDGE_BASE_URL=${origin}/edge/parcels"
  "NEXT_PUBLIC_BUILDING_EDGE_BASE_URL=${origin}/edge/buildings"
  "NEXT_PUBLIC_UNIT_PRICE_EDGE_BASE_URL=${origin}/edge/unit-prices"
  "NEXT_PUBLIC_MAP_EDIT_OVERLAY_BASE_URL=${origin}/edge/map-edits"
  "NEXT_PUBLIC_PLATFORM_API_BASE_URL=${origin}/edge/api"
  # The preview's visitors are the team: every page view reports.
  "NEXT_PUBLIC_RUM_SAMPLE_RATE=1"
  "ZITADEL_ISSUER=https://identity.gongzzang-preview.invalid"
  "ZITADEL_CLIENT_ID=gongzzang-web-preview"
  "ZITADEL_ORGANIZATION_ID=gongzzang-web-preview"
  "ZITADEL_AUDIENCE=gongzzang-web-preview"
  "ZITADEL_REDIRECT_URI=${origin}/api/auth/callback"
  "DATABASE_URL=postgres://preview@session.gongzzang-preview.invalid:5432/gongzzang?sslmode=require"
  "SESSION_SECRET=${session_secret}"
  "INTERNAL_AUTH_SECRET=${internal_auth_secret}"
)

echo "== build (${NODE_VERIFY_IMAGE}, @opennextjs/cloudflare ${OPENNEXT_VERSION})"
printf '%s\n' "${vars[@]}" >"$work/build.env"
git -C "$repo" archive --format=tar -o "$work/src.tar" "$commit" products/gongzzang platforms/foundation-platform/config
mkdir -p "$work/generated/products/gongzzang/apps/web/lib/listings"
cp "$hosts_json" "$work/generated/products/gongzzang/apps/web/lib/platform-hosts.json"
# The listing filters the filter bar draws, generated from the listing contract.
python3 "$repo/scripts/catalog/declared_definitions.py" show --root "$repo" --rev "$commit" \
  --path products/gongzzang/apps/web/lib/listings/listing-filters.json \
  >"$work/generated/products/gongzzang/apps/web/lib/listings/listing-filters.json"
# The report form's reasons and their words, generated from the listing contract.
python3 "$repo/scripts/catalog/declared_definitions.py" show --root "$repo" --rev "$commit" \
  --path products/gongzzang/apps/web/lib/listings/listing-report.json \
  >"$work/generated/products/gongzzang/apps/web/lib/listings/listing-report.json"
tar -rf "$work/src.tar" -C "$work/generated" products/gongzzang/apps/web/lib/platform-hosts.json \
  products/gongzzang/apps/web/lib/listings/listing-filters.json \
  products/gongzzang/apps/web/lib/listings/listing-report.json
docker run -i --rm --env-file "$work/build.env" "$NODE_VERIFY_IMAGE" bash -c "
    set -euo pipefail
    mkdir /src && tar -xf - -C /src
    cd /src/products/gongzzang
    corepack enable >&2
    # OpenNext bundles from a flat node_modules; pnpm's isolated layout hides next's optional peers.
    # pnpm 11 and later read settings from pnpm_config_* variables or pnpm-workspace.yaml, not .npmrc.
    export pnpm_config_node_linker=hoisted
    pnpm install --frozen-lockfile --filter '@gongzzang/web...' >&2
    pnpm --filter @gongzzang/web add -D @opennextjs/cloudflare@${OPENNEXT_VERSION} wrangler@${WRANGLER_VERSION} >&2
    cd apps/web
    cp ../../scripts/web-preview/open-next.config.ts ../../scripts/web-preview/wrangler.jsonc .
    npx opennextjs-cloudflare build >&2
    tar -cf - .open-next
  " <"$work/src.tar" >"$work/build.tar"

app="$work/app"
mkdir -p "$app"
tar -xf "$work/build.tar" -C "$app"
cp "$here"/{wrangler.jsonc,worker.mjs,edge-relay.mjs} "$app/"
cp "$hosts_json" "$app/platform-hosts.json"

echo "== runtime manifest snapshot"
manifest="$app/.open-next/assets/catalog/v1/vector-tiles/runtime-manifest"
mkdir -p "$(dirname "$manifest")"
curl -fsS -m 20 "$manifest_url" | node -e '
  // Tiles are fetched through the preview (edge-relay.mjs), so each unit points at /edge/tiles.
  let s = ""; process.stdin.on("data", (d) => (s += d)).on("end", () => {
    const m = JSON.parse(s);
    if (m.schema_version !== 2) throw new Error(`runtime manifest schema ${m.schema_version}, expected 2`);
    for (const unit of Object.values(m.publication_units)) {
      const template = new URL(unit.source.tiles_url_template.replace(/[{}]/g, "_"));
      if (template.host !== process.argv[2]) throw new Error(`unexpected tile host ${template.host}`);
      unit.source.tiles_url_template = unit.source.tiles_url_template.replace(`https://${process.argv[2]}`, process.argv[1] + "/edge/tiles");
    }
    process.stdout.write(JSON.stringify(m));
  });' "$origin" "$tiles_host" >"$manifest"

echo "== size"
(cd "$app" && wrangler deploy --dry-run --outdir "$work/dist") | tee "$work/dry-run.log" | grep -i "total upload" || true
gzip_kib=$(sed -n 's/.*gzip: \([0-9.]*\) KiB.*/\1/p' "$work/dry-run.log" | tail -1)
[[ -n "$gzip_kib" ]] || { echo "could not read the compressed size" >&2; exit 1; }
if node -e "process.exit(Number(process.argv[1]) > ${max_gzip_kib} ? 0 : 1)" "$gzip_kib"; then
  echo "compressed Worker is ${gzip_kib} KiB, over the free plan's ${max_gzip_kib} KiB: not deploying" >&2
  exit 1
fi

echo "== deploy"
var_args=()
for v in "${vars[@]}"; do var_args+=(--var "${v/=/:}"); done
(cd "$app" && wrangler deploy "${var_args[@]}" --message "preview ${commit}")

echo "== verify"
expect() {
  local want=$1 url=$2 got
  for _ in $(seq 1 12); do
    got=$(curl -s -o /dev/null -w '%{http_code}' "$url")
    [[ "$got" == "$want" ]] && { echo "ok ${got} ${url}"; return; }
    sleep 5
  done
  echo "FAILED ${url}: ${got}, want ${want}" >&2
  return 1
}
expect 200 "${origin}/listings"
expect 200 "${origin}/catalog/v1/vector-tiles/runtime-manifest"
expect 200 "${origin}/edge/map-edits/overlay/admin"
expect 200 "${origin}/edge/api/v1/listings?limit=1"
expect 404 "${origin}/profile"
expect 404 "${origin}/api/proxy/listings"
# The workers.dev name answers only CloudFront; a visitor there moves to the front door (edge-relay.mjs).
expect 301 "${workers_dev}/listings"
[[ "$(curl -s -o /dev/null -w '%{redirect_url}' "${workers_dev}/listings?p=x" || true)" == "${origin}/listings?p=x" ]] ||
  { echo "FAILED ${workers_dev}/listings does not move to ${origin}/listings" >&2; exit 1; }
echo "preview is live: ${origin}/listings"
