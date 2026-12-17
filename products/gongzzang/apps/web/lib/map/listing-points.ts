import { LISTING_TYPE_COLOR_FALLBACK } from "@gongzzang/ui/tokens.js";

/**
 * The map's listings: one GeoJSON source the list fills (`/v1/listings?f=geojson&bbox=…&filter=…`, root ADR-0658
 * slice 5), so the map and the list ask one question. Each feature is a listing at its parcel's centre.
 */
export const LISTING_POINT_SOURCE_ID = "listing-points";
export const LISTING_POINT_LAYER_ID = "listing-points-circle";
// The PNU anchor markers' layer id, which a complex click yields to. The markers come back from the v2 runtime
// manifest's `parcel_anchor*` units (root ADR-0225 step 1); until then no such layer is on the map.
export const PARCEL_ANCHOR_MARKER_TILE_CIRCLE_LAYER_ID = "parcel-anchor-markers-circle";

export const EMPTY_LISTING_POINTS = { type: "FeatureCollection", features: [] } as const;

/** The source (empty until the first answer) and its circle layer. */
export const LISTING_POINT_SOURCE = { type: "geojson", data: EMPTY_LISTING_POINTS } as const;
export const LISTING_POINT_LAYER = {
  id: LISTING_POINT_LAYER_ID,
  type: "circle",
  source: LISTING_POINT_SOURCE_ID,
  paint: {
    "circle-color": LISTING_TYPE_COLOR_FALLBACK,
    "circle-opacity": 0.96,
    "circle-radius": ["interpolate", ["linear"], ["zoom"], 8, 4, 14, 6, 18, 9],
    "circle-stroke-color": "#ffffff",
    "circle-stroke-opacity": 0.96,
    "circle-stroke-width": ["interpolate", ["linear"], ["zoom"], 8, 1, 14, 1.5, 18, 2],
  },
} as const;
