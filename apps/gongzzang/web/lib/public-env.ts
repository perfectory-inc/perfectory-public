import platformHosts from "./platform-hosts.json";

/**
 * The addresses the browser asks, all inlined at build time. `env.ts` checks them when the server starts, and that
 * check stays there: here it would put a validator (35 KB) into every page.
 *
 * The serving hosts are the gateways' `public_hostname`s of the foundation connection contract, generated into
 * ./platform-hosts.json (scripts/catalog/declared_definitions.py, SSOT item 7): no host is written here. Every
 * gateway answers on the one front door host, each under its own path, so a reader adds its path to a base held
 * without its closing slash.
 */
const servedAt = (given: string | undefined, gateway: keyof typeof platformHosts.public): string =>
  (given ?? `https://${platformHosts.public[gateway]}`).replace(/\/+$/, "");

export const env = {
  // The runtime manifest the map reads; absent, the tile gateway's (lib/map/vector-tile-manifest.ts).
  NEXT_PUBLIC_TILES_MANIFEST_URL: process.env.NEXT_PUBLIC_TILES_MANIFEST_URL?.trim() || undefined,
  // The R2 edge that serves pre-baked parcel-by-PNU JSON, which the browser reads with no server hop.
  NEXT_PUBLIC_PARCEL_EDGE_BASE_URL: servedAt(
    process.env.NEXT_PUBLIC_PARCEL_EDGE_BASE_URL,
    "parcel_by_pnu_gateway",
  ),
  NEXT_PUBLIC_BUILDING_EDGE_BASE_URL: servedAt(
    process.env.NEXT_PUBLIC_BUILDING_EDGE_BASE_URL,
    "building_by_pnu_gateway",
  ),
  // The industrial-complex index and profiles.
  NEXT_PUBLIC_PROFILE_EDGE_BASE_URL: servedAt(
    process.env.NEXT_PUBLIC_PROFILE_EDGE_BASE_URL,
    "profile_gateway",
  ),
  // The unit price lane's gateway.
  NEXT_PUBLIC_UNIT_PRICE_EDGE_BASE_URL: servedAt(
    process.env.NEXT_PUBLIC_UNIT_PRICE_EDGE_BASE_URL,
    "by_pnu_lanes.unit-price",
  ),
  // The edit store's public overlay of admin polygon edits not yet baked into the tiles.
  NEXT_PUBLIC_MAP_EDIT_OVERLAY_BASE_URL: servedAt(
    process.env.NEXT_PUBLIC_MAP_EDIT_OVERLAY_BASE_URL,
    "map_edit_gateway",
  ),
  // The API platform's edge Worker: the listings.
  NEXT_PUBLIC_PLATFORM_API_BASE_URL: servedAt(
    process.env.NEXT_PUBLIC_PLATFORM_API_BASE_URL,
    "api_edge",
  ),
};
