import { LISTING_OPENED_COLOR, LISTING_POINT_COLOR } from "@gongzzang/ui/tokens/map";

/**
 * The map's listings: one GeoJSON source the list fills (`/v1/listings?f=geojson&bbox=…&filter=…`),
 * so the map and the list ask one question. Each feature is a listing at its parcel's centre.
 */
export const LISTING_POINT_SOURCE_ID = "listing-points";
export const LISTING_POINT_LAYER_ID = "listing-points-circle";

export const EMPTY_LISTING_POINTS = { type: "FeatureCollection", features: [] } as const;

/** The unseen ring round each dot that a finger may land on. */
export const LISTING_POINT_TOUCH_LAYER_ID = "listing-points-touch";

/** The source (empty until the first answer) and its circle layer. */
export const LISTING_POINT_SOURCE = { type: "geojson", data: EMPTY_LISTING_POINTS } as const;
export const LISTING_POINT_LAYER = {
  id: LISTING_POINT_LAYER_ID,
  type: "circle",
  source: LISTING_POINT_SOURCE_ID,
  paint: {
    "circle-color": LISTING_POINT_COLOR,
    "circle-opacity": 0.96,
    "circle-radius": ["interpolate", ["linear"], ["zoom"], 8, 6, 14, 8, 18, 11],
    "circle-stroke-color": "#ffffff",
    "circle-stroke-opacity": 0.96,
    "circle-stroke-width": 2,
  },
} as const;
export const LISTING_POINT_TOUCH_LAYER = {
  id: LISTING_POINT_TOUCH_LAYER_ID,
  type: "circle",
  source: LISTING_POINT_SOURCE_ID,
  paint: { "circle-radius": 22, "circle-opacity": 0 },
} as const;

/** The listing whose panel is open: a bigger dot of its own, drawn even when the filters leave the listing out. */
export const LISTING_OPENED_SOURCE_ID = "listing-opened";
export const LISTING_OPENED_LAYER = {
  id: "listing-opened-circle",
  type: "circle",
  source: LISTING_OPENED_SOURCE_ID,
  paint: {
    "circle-color": LISTING_OPENED_COLOR,
    "circle-radius": ["interpolate", ["linear"], ["zoom"], 8, 10, 14, 12, 18, 15],
    "circle-stroke-color": "#ffffff",
    "circle-stroke-width": 3,
  },
} as const;

type Pixel = { readonly x: number; readonly y: number };
type Hit = {
  readonly geometry?: { readonly coordinates?: unknown };
  readonly properties?: Readonly<Record<string, unknown>>;
};

/** How near an edge a dot may be and still be seen whole. */
const EDGE = 24;

/** How far a map moves to bring `dot` to the middle of the `width` × `height` of it that is seen; `null` if it is seen. */
export function moveToSee(dot: Pixel, width: number, height: number): Pixel | null {
  const seen = (at: number, size: number) => at >= EDGE && at <= size - EDGE;
  if (seen(dot.x, width) && seen(dot.y, height)) return null;
  return { x: dot.x - width / 2, y: dot.y - height / 2 };
}

/** Of the listings whose rings a press landed in, the one whose dot is nearest. */
export function nearestListing(
  hits: readonly Hit[],
  press: Pixel | undefined,
  project: ((at: unknown) => Pixel) | undefined,
): string | undefined {
  const far = (hit: Hit) => {
    if (!press || !project || !hit.geometry?.coordinates) return 0;
    const at = project(hit.geometry.coordinates);
    return (at.x - press.x) ** 2 + (at.y - press.y) ** 2;
  };
  const [nearest] = [...hits].sort((a, b) => far(a) - far(b));
  const id = nearest?.properties?.listing_id;
  return typeof id === "string" && id !== "" ? id : undefined;
}
