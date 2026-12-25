import {
  COUNT_IMAGE_PREFIX,
  HAS_TAG,
  LISTING_DOT_IMAGE,
  LISTING_DOT_ON_IMAGE,
  listingImage,
  MANY,
  SHADOW,
  type TagFacts,
  type TagWords,
  tagImage,
} from "@/lib/map/listing-images";
import type { MapboxGLLike } from "@/lib/map/listing-map-runtime";

/**
 * The map's listings: the platform's vector tiles of them (`/v1/listings/tiles/{z}/{x}/{y}?filter=…`), so the map
 * and the list ask one question. A tile's layer `listings` holds a point per cell, or per parcel from zoom 14: how
 * many listings it stands for (`count`), the one parcel they are on (`pnu`), and of a single one which it is
 * (`listing_id`), its category, area and price.
 */
export const LISTING_POINT_SOURCE_ID = "listing-points";
/** The unseen ring round each dot that a finger may land on. */
export const LISTING_POINT_TOUCH_LAYER_ID = "listing-points-touch";

/** From this zoom a tile holds each parcel by itself: closer in, the map draws these tiles and asks for no more. */
const DEEPEST_TILE_ZOOM = 14;

const TOUCH_LAYER = {
  type: "circle",
  paint: { "circle-radius": ["step", ["get", "count"], 22, MANY, 24], "circle-opacity": 0 },
};
/** A dot for one listing, a circle with their number for several. None of them ever gives way. */
const DOT_LAYER = {
  type: "symbol",
  layout: {
    "icon-image": [
      "case",
      [">", ["get", "count"], 1],
      ["concat", COUNT_IMAGE_PREFIX, ["to-string", ["get", "count"]]],
      LISTING_DOT_IMAGE,
    ],
    "icon-allow-overlap": true,
    "icon-padding": 0,
  },
};
/** Its square corner over the dot, clear of it: a tag that would cover any dot or another tag is not drawn. */
const tagAbove = (dot: number) => ({
  "icon-anchor": "bottom-left",
  "icon-offset": [-dot - SHADOW, -dot - 1],
  "icon-padding": 0,
});
/** What one listing is and asks, over its dot. Under the dots in the drawing, so every dot has its place first. */
const TAG_LAYER = {
  type: "symbol",
  filter: HAS_TAG,
  layout: { ...tagAbove(8), "icon-image": tagImage(false, false) },
};

/** One source's listings: the rings, then the tags, then the dots. */
const layersOf = (source: string, ofTheTiles = {}) => [
  { ...TOUCH_LAYER, ...ofTheTiles, source, id: `${source}-touch` },
  { ...TAG_LAYER, ...ofTheTiles, source, id: `${source}-tag` },
  { ...DOT_LAYER, ...ofTheTiles, source, id: `${source}-dot` },
];
const TILE_LAYERS = layersOf(LISTING_POINT_SOURCE_ID, { "source-layer": "listings" });

/** The listing whose panel is open: a bigger dot and a filled tag, drawn even when the filters leave the listing out. */
export const LISTING_OPENED_SOURCE_ID = "listing-opened";
const LISTING_OPENED_SOURCE = {
  type: "geojson",
  data: { type: "FeatureCollection", features: [] },
};
const [OPENED_DOT_LAYER_ID, OPENED_TAG_LAYER_ID] = ["listing-opened-dot", "listing-opened-tag"];
const OPENED_LAYERS = [
  {
    ...DOT_LAYER,
    id: OPENED_DOT_LAYER_ID,
    source: LISTING_OPENED_SOURCE_ID,
    layout: { ...DOT_LAYER.layout, "icon-image": LISTING_DOT_ON_IMAGE },
  },
  {
    ...TAG_LAYER,
    id: OPENED_TAG_LAYER_ID,
    source: LISTING_OPENED_SOURCE_ID,
    layout: {
      ...tagAbove(11),
      "icon-image": tagImage(true, false),
      "icon-allow-overlap": true,
    },
  },
];

/** The kept listings, drawn in place of the tiles' while the member looks through them. */
const LISTING_KEPT_SOURCE_ID = "listing-kept";
const KEPT_LAYERS = layersOf(LISTING_KEPT_SOURCE_ID);

const TAG_LAYER_IDS = [
  OPENED_TAG_LAYER_ID,
  `${LISTING_KEPT_SOURCE_ID}-tag`,
  `${LISTING_POINT_SOURCE_ID}-tag`,
];
/** Every layer a press on which is a press on a listing. */
export const LISTING_PRESS_LAYER_IDS = [
  ...TAG_LAYER_IDS,
  LISTING_POINT_TOUCH_LAYER_ID,
  `${LISTING_KEPT_SOURCE_ID}-touch`,
];

/** The map's own images, and its events that name no layer. */
type ImageBridge = {
  on?: (event: string, handler: (e: { id: string }) => void) => void;
  hasImage?: (id: string) => boolean;
  addImage?: (id: string, image: ImageData, options: { pixelRatio: number }) => void;
};

/** Draws the listings of the tiles at `tilesUrl`, in place of the ones drawn before, under the opened one. */
export function drawListings(mb: MapboxGLLike, tilesUrl: string, words: TagWords): void {
  const drawn = mb.getSource?.(LISTING_POINT_SOURCE_ID) as
    | { setTiles?: (tiles: string[]) => void }
    | undefined;
  if (drawn) {
    drawn.setTiles?.([tilesUrl]);
    return;
  }
  const images = mb as unknown as ImageBridge;
  images.on?.("styleimagemissing", ({ id }) => {
    if (images.hasImage?.(id)) return;
    const made = listingImage(id, words);
    if (made) images.addImage?.(id, made.image, { pixelRatio: made.pixelRatio });
  });
  mb.addSource?.(LISTING_POINT_SOURCE_ID, {
    type: "vector",
    tiles: [tilesUrl],
    minzoom: 0,
    maxzoom: DEEPEST_TILE_ZOOM,
  });
  for (const layer of TILE_LAYERS) mb.addLayer?.(layer);
  mb.addSource?.(LISTING_OPENED_SOURCE_ID, LISTING_OPENED_SOURCE);
  for (const layer of OPENED_LAYERS) mb.addLayer?.(layer);
}

/** Writes the areas of the tags in 평, or in ㎡. */
export function measureTags(mb: MapboxGLLike, pyeong: boolean): void {
  for (const id of TAG_LAYER_IDS) {
    if (!mb.getLayer?.(id)) continue;
    mb.setLayoutProperty?.(id, "icon-image", tagImage(id === OPENED_TAG_LAYER_ID, pyeong));
  }
}

/** One listing on the map: where it is and what its tag says. */
export interface ListingDot {
  readonly id: string;
  readonly at: readonly [lon: number, lat: number];
  readonly tag: TagFacts;
}

/** Draws only the `kept` listings, under the opened one; with `null` every listing of the tiles again. */
export function drawKept(mb: MapboxGLLike, kept: readonly ListingDot[] | null): void {
  for (const { id } of TILE_LAYERS) {
    if (mb.getLayer?.(id)) mb.setLayoutProperty?.(id, "visibility", kept ? "none" : "visible");
  }
  if (kept && !mb.getSource?.(LISTING_KEPT_SOURCE_ID)) {
    mb.addSource?.(LISTING_KEPT_SOURCE_ID, LISTING_OPENED_SOURCE);
    for (const layer of KEPT_LAYERS) mb.addLayer?.(layer, OPENED_DOT_LAYER_ID);
  }
  fillPoints(mb, LISTING_KEPT_SOURCE_ID, kept ?? []);
}

/** Puts one point per dot into a GeoJSON source of ours, said as a tile says it. */
export function fillPoints(mb: MapboxGLLike, sourceId: string, dots: readonly ListingDot[]): void {
  const source = mb.getSource?.(sourceId) as { setData?: (data: unknown) => void } | undefined;
  source?.setData?.({
    type: "FeatureCollection",
    features: dots.map(({ id, at, tag }) => ({
      type: "Feature",
      properties: { ...tag, count: 1, listing_id: id },
      geometry: { type: "Point", coordinates: at },
    })),
  });
}

type Pixel = { readonly x: number; readonly y: number };
type Hit = {
  readonly layer?: { readonly id: string };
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

/** What a press means: the tag it landed on, or of the dots whose rings it landed in the nearest. */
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
  const nearest =
    hits.find(({ layer }) => layer && TAG_LAYER_IDS.includes(layer.id)) ??
    [...hits].sort((a, b) => far(a) - far(b))[0];
  if (!nearest) return undefined;
  const said = (name: string) => {
    const value = nearest.properties?.[name];
    return typeof value === "string" && value !== "" ? value : undefined;
  };
  return { listingId: said("listing_id"), pnu: said("pnu") };
}
