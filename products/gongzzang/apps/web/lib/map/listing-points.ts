import { LISTING_OPENED_COLOR, LISTING_POINT_COLOR } from "@/lib/map/colors";
import type { MapboxGLLike } from "@/lib/map/listing-map-runtime";

/**
 * The map's listings: the platform's vector tiles of them (`/v1/listings/tiles/{z}/{x}/{y}?filter=…`), so the map
 * and the list ask one question. A tile's layer `listings` holds a point per cell, or per parcel from zoom 14: how
 * many listings it stands for (`count`), the one it is (`listing_id`) and the one parcel they are on (`pnu`).
 */
export const LISTING_POINT_SOURCE_ID = "listing-points";
export const LISTING_POINT_LAYER_ID = "listing-points-circle";
/** The unseen ring round each dot that a finger may land on. */
export const LISTING_POINT_TOUCH_LAYER_ID = "listing-points-touch";
export const COUNT_IMAGE_PREFIX = "listing-count-";

/** From this zoom a tile holds each parcel by itself: closer in, the map draws these tiles and asks for no more. */
const DEEPEST_TILE_ZOOM = 14;

const OF_THE_TILES = { source: LISTING_POINT_SOURCE_ID, "source-layer": "listings" };

/** A dot's radius: `one` for a single listing, larger the more it stands for. */
const radius = (one: number) => ["step", ["get", "count"], one, 2, 12, 10, 15, 100, 19];

const LISTING_POINT_LAYER = {
  ...OF_THE_TILES,
  id: LISTING_POINT_LAYER_ID,
  type: "circle",
  paint: {
    "circle-color": LISTING_POINT_COLOR,
    "circle-opacity": 0.96,
    "circle-radius": [
      "interpolate",
      ["linear"],
      ["zoom"],
      8,
      radius(6),
      14,
      radius(8),
      18,
      radius(11),
    ],
    "circle-stroke-color": "#ffffff",
    "circle-stroke-opacity": 0.96,
    "circle-stroke-width": 2,
  },
};
const LISTING_POINT_TOUCH_LAYER = {
  ...OF_THE_TILES,
  id: LISTING_POINT_TOUCH_LAYER_ID,
  type: "circle",
  paint: { "circle-radius": 22, "circle-opacity": 0 },
};

/** The listing whose panel is open: a bigger dot of its own, drawn even when the filters leave the listing out. */
export const LISTING_OPENED_SOURCE_ID = "listing-opened";
const LISTING_OPENED_SOURCE = {
  type: "geojson",
  data: { type: "FeatureCollection", features: [] },
};
const LISTING_OPENED_LAYER = {
  id: "listing-opened-circle",
  type: "circle",
  source: LISTING_OPENED_SOURCE_ID,
  paint: {
    "circle-color": LISTING_OPENED_COLOR,
    "circle-radius": ["interpolate", ["linear"], ["zoom"], 8, 10, 14, 12, 18, 15],
    "circle-stroke-color": "#ffffff",
    "circle-stroke-width": 3,
  },
};

/** The count on a point of several, as an image: Naver's map style has no glyphs, so it draws no text of ours. */
const LISTING_COUNT_LAYER = {
  ...OF_THE_TILES,
  id: "listing-points-count",
  type: "symbol",
  filter: [">", ["get", "count"], 1],
  layout: {
    "icon-image": ["concat", COUNT_IMAGE_PREFIX, ["to-string", ["get", "count"]]],
    "icon-allow-overlap": true,
    "icon-ignore-placement": true,
  },
};

/** The map's own images, and its events that name no layer. */
type ImageBridge = {
  on?: (event: string, handler: (e: { id: string }) => void) => void;
  hasImage?: (id: string) => boolean;
  addImage?: (id: string, image: ImageData, options: { pixelRatio: number }) => void;
};

/** Draws the listings of the tiles at `tilesUrl`, in place of the ones drawn before, under the opened one's dot. */
export function drawListings(mb: MapboxGLLike, tilesUrl: string): void {
  const drawn = mb.getSource?.(LISTING_POINT_SOURCE_ID) as
    | { setTiles?: (tiles: string[]) => void }
    | undefined;
  if (drawn) {
    drawn.setTiles?.([tilesUrl]);
    return;
  }
  const images = mb as unknown as ImageBridge;
  images.on?.("styleimagemissing", ({ id }) => {
    if (!id.startsWith(COUNT_IMAGE_PREFIX) || images.hasImage?.(id)) return;
    const image = countImage(Number(id.slice(COUNT_IMAGE_PREFIX.length)));
    if (image) images.addImage?.(id, image, { pixelRatio: COUNT_IMAGE_RATIO });
  });
  mb.addSource?.(LISTING_POINT_SOURCE_ID, {
    type: "vector",
    tiles: [tilesUrl],
    minzoom: 0,
    maxzoom: DEEPEST_TILE_ZOOM,
  });
  mb.addLayer?.(LISTING_POINT_TOUCH_LAYER);
  mb.addLayer?.(LISTING_POINT_LAYER);
  mb.addLayer?.(LISTING_COUNT_LAYER);
  mb.addSource?.(LISTING_OPENED_SOURCE_ID, LISTING_OPENED_SOURCE);
  mb.addLayer?.(LISTING_OPENED_LAYER);
}

/** The kept listings, each a dot of its own, drawn in place of the tiles' while the member looks through them. */
const LISTING_KEPT_SOURCE_ID = "listing-kept";
const LISTING_KEPT_TOUCH_LAYER_ID = "listing-kept-touch";
/** Every layer whose dots open a listing. */
export const LISTING_TOUCH_LAYER_IDS = [LISTING_POINT_TOUCH_LAYER_ID, LISTING_KEPT_TOUCH_LAYER_ID];
const LISTING_KEPT_LAYERS = [
  { ...LISTING_POINT_TOUCH_LAYER, id: LISTING_KEPT_TOUCH_LAYER_ID },
  { ...LISTING_POINT_LAYER, id: "listing-kept-circle" },
].map(({ "source-layer": _, ...layer }) => ({ ...layer, source: LISTING_KEPT_SOURCE_ID }));
const TILE_LAYER_IDS = [LISTING_POINT_TOUCH_LAYER, LISTING_POINT_LAYER, LISTING_COUNT_LAYER].map(
  ({ id }) => id,
);

export interface KeptDot {
  readonly id: string;
  readonly at: readonly [lon: number, lat: number];
}

/** Draws only the `kept` listings, under the opened one's dot; with `null` every listing of the tiles again. */
export function drawKept(mb: MapboxGLLike, kept: readonly KeptDot[] | null): void {
  for (const id of TILE_LAYER_IDS) {
    if (mb.getLayer?.(id)) mb.setLayoutProperty?.(id, "visibility", kept ? "none" : "visible");
  }
  if (kept && !mb.getSource?.(LISTING_KEPT_SOURCE_ID)) {
    mb.addSource?.(LISTING_KEPT_SOURCE_ID, LISTING_OPENED_SOURCE);
    for (const layer of LISTING_KEPT_LAYERS) mb.addLayer?.(layer, LISTING_OPENED_LAYER.id);
  }
  fillPoints(mb, LISTING_KEPT_SOURCE_ID, kept ?? []);
}

/** Puts one point per dot into a GeoJSON source of ours. */
export function fillPoints(
  mb: MapboxGLLike,
  sourceId: string,
  dots: readonly { readonly id?: string; readonly at: readonly [lon: number, lat: number] }[],
): void {
  const source = mb.getSource?.(sourceId) as { setData?: (data: unknown) => void } | undefined;
  source?.setData?.({
    type: "FeatureCollection",
    features: dots.map(({ id, at }) => ({
      type: "Feature",
      properties: { count: 1, ...(id && { listing_id: id }) },
      geometry: { type: "Point", coordinates: at },
    })),
  });
}

const COUNT_IMAGE_RATIO = 2;

/** `count` in white, as its circle holds it: 12, 1.2천. */
function countImage(count: number): ImageData | null {
  const [width, height] = [40 * COUNT_IMAGE_RATIO, 16 * COUNT_IMAGE_RATIO];
  const canvas = document.createElement("canvas");
  [canvas.width, canvas.height] = [width, height];
  const context = canvas.getContext("2d");
  if (!context) return null;
  context.font = `600 ${11 * COUNT_IMAGE_RATIO}px sans-serif`;
  context.fillStyle = "#ffffff";
  context.textAlign = "center";
  context.textBaseline = "middle";
  const label = new Intl.NumberFormat("ko", { notation: "compact" }).format(count);
  context.fillText(label, width / 2, height / 2);
  return context.getImageData(0, 0, width, height);
}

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

/** What a dot stands for: one listing, or several on one parcel, or neither (a cell of several parcels). */
export interface ListingPoint {
  readonly listingId?: string;
  readonly pnu?: string;
}

/** Of the dots whose rings a press landed in, what the nearest stands for. */
export function nearestListing(
  hits: readonly Hit[],
  press: Pixel | undefined,
  project: ((at: unknown) => Pixel) | undefined,
): ListingPoint | undefined {
  const far = (hit: Hit) => {
    if (!press || !project || !hit.geometry?.coordinates) return 0;
    const at = project(hit.geometry.coordinates);
    return (at.x - press.x) ** 2 + (at.y - press.y) ** 2;
  };
  const [nearest] = [...hits].sort((a, b) => far(a) - far(b));
  if (!nearest) return undefined;
  const said = (name: string) => {
    const value = nearest.properties?.[name];
    return typeof value === "string" && value !== "" ? value : undefined;
  };
  return { listingId: said("listing_id"), pnu: said("pnu") };
}
