import {
  resolveVectorTileAllowedOrigins,
  resolveVectorTileRuntimeManifestUrl,
} from "@/lib/map/vector-tile-manifest";
import { env } from "@/lib/public-env";

/**
 * The cross-origin hosts the browser reads map data, panel data and photos from directly. proxy.ts's CSP
 * (`connect-src`, `img-src`) and the root layout's preconnect hints read this one list, so a hint can
 * never name an origin the page is not allowed to fetch.
 */
export function browserDataOrigins() {
  return {
    // The manifest's host; tile URLs follow the manifest.
    tiles: resolveVectorTileAllowedOrigins(),
    // The admin edit overlay is read alongside the tiles.
    mapEdits: new URL(env.NEXT_PUBLIC_MAP_EDIT_OVERLAY_BASE_URL).origin,
    // The panels' by-PNU edges, each its own lane; every photo is served beside the parcels (parcelMediaStore).
    parcels: new URL(env.NEXT_PUBLIC_PARCEL_EDGE_BASE_URL).origin,
    buildings: new URL(env.NEXT_PUBLIC_BUILDING_EDGE_BASE_URL).origin,
    unitPrices: new URL(env.NEXT_PUBLIC_UNIT_PRICE_EDGE_BASE_URL).origin,
    profiles: new URL(env.NEXT_PUBLIC_PROFILE_EDGE_BASE_URL).origin,
    // The listing list, from the API platform's edge.
    platformApi: new URL(env.NEXT_PUBLIC_PLATFORM_API_BASE_URL).origin,
  };
}

/** Every data origin, for `connect-src` and `img-src`, each once: the gateways share one front door. */
export function readDataOrigins(): string[] {
  const o = browserDataOrigins();
  return [
    ...new Set([
      ...o.tiles,
      o.mapEdits,
      o.parcels,
      o.buildings,
      o.unitPrices,
      o.profiles,
      o.platformApi,
    ]),
  ];
}

/**
 * The few origins worth a connection before the first request (web.dev: preconnect only the 2-4
 * critical ones): the runtime manifest the map reads first, and the panel edges a click reads.
 * map-edits is left out: it is read in the same tick as the manifest, so a hint gains nothing.
 */
export function preconnectDataOrigins(): string[] {
  const o = browserDataOrigins();
  const manifest = resolveVectorTileRuntimeManifestUrl();
  const first = manifest ? [new URL(manifest).origin] : [];
  return [...new Set([...first, o.parcels, o.buildings, o.unitPrices])];
}
