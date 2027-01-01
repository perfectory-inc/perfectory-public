import { LINE, type MapImage } from "@/lib/map/lettering";
import {
  COUNT_IMAGE_PREFIX,
  HAS_TAG,
  LISTING_DOT_IMAGE,
  LISTING_DOT_ON_IMAGE,
  LISTING_PLATE_IMAGE,
  LISTING_PLATE_ON_IMAGE,
  LISTING_TAIL_IMAGE,
  LISTING_TAIL_ON_IMAGE,
  listingImage,
  MANY,
  SHADOW,
  TAG_PADS,
  TAIL,
  type TagFacts,
  type TagWords,
  tagText,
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

/** From a listing to the edge of its tag's image, whose outermost pixels are shadow. */
const TAG_GAP = TAIL.height - SHADOW - 1;
/** The engine seats a text by its letters: this much, in its letters' height, is the image's way back. */
const TEXT_RISE = 7 / 24;

/**
 * Naver's own layout property: the higher takes its place on the map first, whatever the order of the layers. The names
 * of its shops and apartments have up to some 10^8, and left without one, our tags give way to them. From 10^10 a symbol
 * also hides those that may overlap.
 */
export const FIRST = "symbol-placement-priority";

const TOUCH_LAYER = {
  type: "circle",
  paint: { "circle-radius": ["step", ["get", "count"], 22, MANY, 24], "circle-opacity": 0 },
};
/** The sides of its listing a tag may stand on, best first, by which of the tag's own edges is at the listing. */
const SIDES = ["bottom", "top", "left", "right"] as const;
type Side = (typeof SIDES)[number];
/** How far the tail of a tag above its listing turns to hang from a tag on another side. */
const TURNED = { bottom: 0, top: 180, left: 90, right: 270 } as const satisfies Record<
  Side,
  number
>;
/** The side a point's tag was drawn on, empty while it has none: {@link followTags} says it. */
const TAGGED = ["coalesce", ["feature-state", "tagged"], ""];
/** The point is the opened one, whose own tag is drawn. */
const OPENED = ["boolean", ["feature-state", "opened"], false];
/**
 * A dot for one listing, a circle with their number for several, over any dot it meets. None of them ever gives way,
 * and one whose tag is drawn is not seen but keeps its place: another's tag never comes to stand on it.
 */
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
    // Room around a dot, so that a tag beside it is not read as its own. The tail reaches over it.
    "icon-padding": 5,
    "symbol-sort-key": ["get", "count"],
    [FIRST]: 4e9,
  },
  paint: { "icon-opacity": ["case", ["==", TAGGED, ""], 1, 0] },
};
/**
 * What one listing is and asks, beside its dot. Under the dots in the drawing, so every dot has its place first. It is
 * images in the place of a text's letters (`text-field`: {@link measureTags}), since only a text tries another side when the
 * first is taken.
 */
const TAG_LAYER = {
  type: "symbol",
  filter: HAS_TAG,
  layout: {
    "icon-image": LISTING_PLATE_IMAGE,
    "icon-text-fit": "both",
    "icon-padding": 0,
    "text-size": LINE,
    "text-line-height": 1,
    "text-max-width": 99,
    "text-justify": "left",
    "text-padding": 0,
    "text-variable-anchor": SIDES,
    // Clear of its own dot too, which has its place first; the tail reaches down to it.
    "text-offset": [
      (TAG_GAP + TAG_PADS.side) / LINE,
      (TAG_GAP + TAG_PADS.bottom) / LINE + TEXT_RISE,
    ],
    [FIRST]: 3e9,
  },
  paint: { "text-opacity": ["case", OPENED, 0, 1], "icon-opacity": ["case", OPENED, 0, 1] },
};
/** The tail of a tag that is drawn, its tip where the listing is. It asks no room of its own. */
const tailOf = (side: Side) => ({
  type: "symbol",
  filter: HAS_TAG,
  layout: {
    "icon-image": LISTING_TAIL_IMAGE,
    "icon-anchor": "bottom",
    "icon-rotate": TURNED[side],
    "icon-allow-overlap": true,
    "icon-ignore-placement": true,
  },
  paint: { "icon-opacity": ["case", OPENED, 0, ["==", TAGGED, side], 1, 0] },
});

/** One source's listings: the rings, then the tags, then the dots, then the tails. */
const layersOf = (source: string, ofTheTiles = {}) => [
  { ...TOUCH_LAYER, ...ofTheTiles, source, id: `${source}-touch` },
  { ...TAG_LAYER, ...ofTheTiles, source, id: `${source}-tag` },
  { ...DOT_LAYER, ...ofTheTiles, source, id: `${source}-dot` },
  ...SIDES.map((side) => ({
    ...tailOf(side),
    ...ofTheTiles,
    source,
    id: `${source}-tail-${side}`,
  })),
];
const TILE_LAYER = "listings";
const TILE_LAYERS = layersOf(LISTING_POINT_SOURCE_ID, { "source-layer": TILE_LAYER });

/** The listing whose panel is open and the one pointed at in the list: a filled tag, or a bigger dot while its price is unknown. Drawn even when the filters leave it out. */
export const LISTING_OPENED_SOURCE_ID = "listing-opened";
const LISTING_OPENED_SOURCE = {
  type: "geojson",
  promoteId: "listing_id",
  data: { type: "FeatureCollection", features: [] },
};
const [OPENED_DOT_LAYER_ID, OPENED_TAG_LAYER_ID] = ["listing-opened-dot", "listing-opened-tag"];
const OPENED_LAYERS = [
  {
    ...DOT_LAYER,
    id: OPENED_DOT_LAYER_ID,
    source: LISTING_OPENED_SOURCE_ID,
    filter: ["!", HAS_TAG],
    layout: { ...DOT_LAYER.layout, "icon-image": LISTING_DOT_ON_IMAGE },
  },
  {
    ...TAG_LAYER,
    id: OPENED_TAG_LAYER_ID,
    source: LISTING_OPENED_SOURCE_ID,
    // Always above its listing, over what is there: no other tag moves when one is pointed at.
    layout: {
      ...TAG_LAYER.layout,
      "text-variable-anchor": SIDES.slice(0, 1),
      "icon-image": LISTING_PLATE_ON_IMAGE,
      "icon-allow-overlap": true,
      "icon-ignore-placement": true,
      "text-allow-overlap": true,
      "text-ignore-placement": true,
    },
    paint: {},
  },
  {
    ...tailOf("bottom"),
    id: "listing-opened-tail",
    source: LISTING_OPENED_SOURCE_ID,
    layout: { ...tailOf("bottom").layout, "icon-image": LISTING_TAIL_ON_IMAGE },
    paint: {},
  },
];

/** The kept listings, drawn in place of the tiles' while the member looks through them. */
const LISTING_KEPT_SOURCE_ID = "listing-kept";
const KEPT_LAYERS = layersOf(LISTING_KEPT_SOURCE_ID);

const MANY_TAG_LAYER_IDS = [`${LISTING_KEPT_SOURCE_ID}-tag`, `${LISTING_POINT_SOURCE_ID}-tag`];
const TAG_LAYER_IDS = [OPENED_TAG_LAYER_ID, ...MANY_TAG_LAYER_IDS];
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
  addImage?: (id: string, image: ImageData, options: Omit<MapImage, "image">) => void;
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
    const made = listingImage(id);
    if (!made) return;
    const { image, ...options } = made;
    images.addImage?.(id, image, options);
  });
  mb.addSource?.(LISTING_POINT_SOURCE_ID, {
    type: "vector",
    tiles: [tilesUrl],
    minzoom: 0,
    maxzoom: DEEPEST_TILE_ZOOM,
    promoteId: "listing_id",
  });
  for (const layer of TILE_LAYERS) mb.addLayer?.(layer);
  mb.addSource?.(LISTING_OPENED_SOURCE_ID, LISTING_OPENED_SOURCE);
  for (const layer of OPENED_LAYERS) mb.addLayer?.(layer);
  measureTags(mb, words, false);
  followTags(mb);
}

/** What {@link followTags} asks of the map. */
type StateBridge = {
  on?: (event: string, handler: () => void) => void;
  setFeatureState?: (of: Record<string, unknown>, state: PointState) => void;
  project?: (at: unknown) => Pixel;
};
type PointState = { readonly tagged: Side | "" } | { readonly opened: boolean };

/** Says `state` of the listing `id`, wherever it is drawn as one of many. */
function sayOf(mb: MapboxGLLike, id: unknown, state: PointState): void {
  for (const source of [LISTING_POINT_SOURCE_ID, LISTING_KEPT_SOURCE_ID]) {
    if (!mb.getSource?.(source)) continue;
    const layer = source === LISTING_POINT_SOURCE_ID && { sourceLayer: TILE_LAYER };
    (mb as unknown as StateBridge).setFeatureState?.({ source, id, ...layer }, state);
  }
}

/** Well inside a tag, from its listing. */
const INSIDE = TAG_GAP + 12;
/** Where a tag is when it stands on each side of its listing. */
const TOWARD = {
  bottom: [0, -INSIDE],
  top: [0, INSIDE],
  left: [INSIDE, 0],
  right: [-INSIDE, 0],
} as const satisfies Record<Side, readonly [number, number]>;

/**
 * Shows each listing by its tag or by its dot, never both. Which tags there is room for, and on which side, only the
 * map knows: asked when it comes to rest, it leaves out those it did not draw.
 */
function followTags(mb: MapboxGLLike): void {
  const map = mb as unknown as StateBridge;
  let tagged = new Map<unknown, Side>();
  const drawnAt = (at?: unknown) => {
    const layers = MANY_TAG_LAYER_IDS.filter((id) => mb.getLayer?.(id));
    return (mb.queryRenderedFeatures?.(at, { layers }) ?? []) as readonly Hit[];
  };
  const sideOf = ({ geometry, properties }: Hit) => {
    const at = geometry?.coordinates ? map.project?.(geometry.coordinates) : undefined;
    if (!at) return SIDES[0];
    const here = ([x, y]: readonly [number, number]) =>
      drawnAt([at.x + x, at.y + y]).some(
        (hit) => hit.properties?.listing_id === properties?.listing_id,
      );
    return SIDES.find((side) => here(TOWARD[side])) ?? SIDES[0];
  };
  map.on?.("idle", () => {
    const now = new Map(drawnAt().map((hit) => [hit.properties?.listing_id, sideOf(hit)]));
    for (const id of tagged.keys()) if (!now.has(id)) sayOf(mb, id, { tagged: "" });
    for (const [id, side] of now) if (tagged.get(id) !== side) sayOf(mb, id, { tagged: side });
    tagged = now;
  });
}

/** Writes the areas of the tags in 평, or in ㎡. */
export function measureTags(mb: MapboxGLLike, words: TagWords, pyeong: boolean): void {
  for (const id of TAG_LAYER_IDS) {
    if (!mb.getLayer?.(id)) continue;
    const text = tagText(words, id === OPENED_TAG_LAYER_ID, pyeong);
    // Unchecked: the check asks for the letters Naver's style does not have, and an image needs none.
    mb.setLayoutProperty?.(id, "text-field", text, { validate: false });
  }
}

/** Draws the tags of the many from `zoom` on; farther out they are their dots alone. */
export function tagsFrom(mb: MapboxGLLike, zoom: number): void {
  const map = mb as { setLayerZoomRange?: (id: string, least: number, most: number) => void };
  for (const id of MANY_TAG_LAYER_IDS)
    if (mb.getLayer?.(id)) map.setLayerZoomRange?.(id, zoom, DEEPEST_ZOOM);
}
/** The map program's own end of a layer's zooms. */
const DEEPEST_ZOOM = 24;

/** Draws the `opened` listings over the others, in place of their own tags; answers how to give those back. */
export function drawOpened(mb: MapboxGLLike, opened: readonly ListingDot[]): () => void {
  fillPoints(mb, LISTING_OPENED_SOURCE_ID, opened);
  for (const { id } of opened) sayOf(mb, id, { opened: true });
  return () => {
    for (const { id } of opened) sayOf(mb, id, { opened: false });
  };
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
function fillPoints(mb: MapboxGLLike, sourceId: string, dots: readonly ListingDot[]): void {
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
