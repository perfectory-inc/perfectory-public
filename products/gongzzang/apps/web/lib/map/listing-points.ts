import { LISTING_TYPE_COLOR_FALLBACK } from "@gongzzang/ui/tokens.js";
import type { MapboxGLLike } from "@/lib/map/listing-map-runtime";

/**
 * The map's listings: the platform's vector tiles of them (`/v1/listings/tiles/{z}/{x}/{y}?filter=…`), so the map
 * and the list ask one question. A tile's layer `listings` holds a point per cell, or per parcel from zoom 14: how
 * many listings it stands for (`count`), the one it is (`listing_id`) and the one parcel they are on (`pnu`).
 */
export const LISTING_POINT_SOURCE_ID = "listing-points";
export const LISTING_POINT_LAYER_ID = "listing-points-circle";
export const COUNT_IMAGE_PREFIX = "listing-count-";

/** From this zoom a tile holds each parcel by itself: closer in, the map draws these tiles and asks for no more. */
const DEEPEST_TILE_ZOOM = 14;

/** A circle's radius: `one` for a single listing, larger the more a point stands for. */
const radius = (one: number) => ["step", ["get", "count"], one, 2, 11, 10, 14, 100, 18];

const LISTING_POINT_LAYER = {
  id: LISTING_POINT_LAYER_ID,
  type: "circle",
  source: LISTING_POINT_SOURCE_ID,
  "source-layer": "listings",
  paint: {
    "circle-color": LISTING_TYPE_COLOR_FALLBACK,
    "circle-opacity": 0.96,
    "circle-radius": [
      "interpolate",
      ["linear"],
      ["zoom"],
      8,
      radius(4),
      14,
      radius(6),
      18,
      radius(9),
    ],
    "circle-stroke-color": "#ffffff",
    "circle-stroke-opacity": 0.96,
    "circle-stroke-width": ["interpolate", ["linear"], ["zoom"], 8, 1, 14, 1.5, 18, 2],
  },
};

/** The count on a point of several, as an image: Naver's map style has no glyphs, so it draws no text of ours. */
const LISTING_COUNT_LAYER = {
  id: "listing-points-count",
  type: "symbol",
  source: LISTING_POINT_SOURCE_ID,
  "source-layer": "listings",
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

/** Draws the listings of the tiles at `tilesUrl`, in place of the ones drawn before. */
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
  mb.addLayer?.(LISTING_POINT_LAYER);
  mb.addLayer?.(LISTING_COUNT_LAYER);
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
