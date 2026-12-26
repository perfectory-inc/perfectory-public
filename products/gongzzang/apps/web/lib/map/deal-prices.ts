import type { DealSpot } from "@/lib/deals/on-map";
import { DEAL_MARK_COLOR } from "@/lib/map/colors";
import { type DealWriting, dealWriting, pieceImage } from "@/lib/map/deal-images";
import { LINE, written as writtenIn } from "@/lib/map/lettering";
import type { MapboxGLLike } from "@/lib/map/listing-map-runtime";
import {
  FIRST,
  LISTING_POINT_TOUCH_LAYER_ID,
  LISTING_PRESS_LAYER_IDS,
} from "@/lib/map/listing-points";

/** What a price on the map is of, from afar to near. */
export const DEAL_LEVELS = ["sigungu", "legal_dong", "parcel"] as const;
export type DealLevel = (typeof DEAL_LEVELS)[number];
/** From these zooms the 읍면동 stand in place of the 시군구, and the parcels among the 읍면동. */
export const DONG_ZOOM = 11;
export const PARCEL_ZOOM = 14;

export const levelAt = (zoom: number): DealLevel => {
  if (zoom < DONG_ZOOM) return "sigungu";
  return zoom < PARCEL_ZOOM ? "legal_dong" : "parcel";
};

const sourceOf = (level: DealLevel) => `deal-${level}`;
const EMPTY = { type: "FeatureCollection", features: [] };

/** The sides of its place a price may stand on, best first, by which of its own edges is there. */
const SIDES = ["bottom", "top", "left", "right"] as const;
type Side = "center" | (typeof SIDES)[number];
const sidesOf = (level: DealLevel): readonly Side[] =>
  level === "parcel" ? SIDES : ["center", ...SIDES];
/** How far from its place a price stands, across and down, in pixels. */
const OFF = [6, 11] as const;
/** The map counts from the text, not from the plate, which is this much larger. */
const PLATE = [7, 4] as const;
/**
 * A price is a text for one more reason than its letters: only a text tries another side of its place when the first is
 * taken. `first` settles who gives way: the listings (`listing-points.ts`) to none, then a parcel's price, then, among
 * the parcels, that of the 읍면동 they are in, whose deals may have no known parcel.
 */
const priceLayer = (
  id: string,
  level: DealLevel,
  first: number,
  zooms: { readonly minzoom?: number; readonly maxzoom?: number },
) => ({
  id,
  type: "symbol",
  source: sourceOf(level),
  ...zooms,
  filter: ["has", "plate"],
  layout: {
    "symbol-sort-key": ["get", "order"],
    "icon-image": ["get", "plate"],
    "icon-text-fit": "both",
    "text-size": LINE,
    "text-line-height": 1,
    "text-max-width": 99,
    "text-padding": 2,
    "text-variable-anchor": sidesOf(level),
    "text-offset": OFF.map((far, at) => (far + (PLATE[at] ?? 0)) / LINE),
    [FIRST]: first,
  },
});
const PRICE_LAYERS = [
  priceLayer("deal-sigungu", "sigungu", 2e9, { maxzoom: DONG_ZOOM }),
  priceLayer("deal-dong", "legal_dong", 2e9, { minzoom: DONG_ZOOM, maxzoom: PARCEL_ZOOM }),
  priceLayer("deal-dong-near", "legal_dong", 1e9, { minzoom: PARCEL_ZOOM }),
  priceLayer("deal-parcel", "parcel", 1.5e9, { minzoom: PARCEL_ZOOM }),
];
/** No tag has more lines (a region's name and a price for each kind), nor a line of a tag more images. */
const [LINES, PIECES] = [4, 20];
const pieceAt = (line: number, at: number) => `${line}.${at}`;
/** What a price says, by the names its images have in it. */
const SAYS = writtenIn(
  ...Array.from({ length: LINES }, (_, line) => ({
    of: Array.from({ length: PIECES }, (_, at) => ["coalesce", ["get", pieceAt(line, at)], ""]),
    on: ["has", pieceAt(line, 0)],
  })),
);
const saysOf = ({ plate, lines }: DealWriting) => ({
  plate,
  ...Object.fromEntries(
    lines.flatMap((line, nth) => line.map((name, at) => [pieceAt(nth, at), name])),
  ),
});
/** What stands over the map, as squares nothing is seen of: a price takes no place under it. */
export const DEAL_COVER_LAYER_ID = "deal-cover";
const COVER_IMAGE_SIZE = 8;
const COVER_LAYER = {
  id: DEAL_COVER_LAYER_ID,
  type: "symbol",
  source: DEAL_COVER_LAYER_ID,
  layout: {
    "icon-image": DEAL_COVER_LAYER_ID,
    "icon-size": ["/", ["get", "side"], COVER_IMAGE_SIZE],
    "icon-allow-overlap": true,
    "icon-padding": 0,
    // After the listings, whose tags stay as they are, and before every price.
    [FIRST]: 2.5e9,
  },
};
/** Where a parcel with a deal is whose price found no room. */
const MARK_LAYER = {
  id: "deal-parcel-mark",
  type: "circle",
  source: sourceOf("parcel"),
  minzoom: PARCEL_ZOOM,
  paint: {
    "circle-radius": 3,
    "circle-color": "#ffffff",
    "circle-stroke-color": DEAL_MARK_COLOR,
    "circle-stroke-width": 1.5,
  },
};
/** Every layer a press on which is a press on a price: the parcel or the complex under it stays shut. */
export const DEAL_PRESS_LAYER_IDS = PRICE_LAYERS.map(({ id }) => id);

type Bridge = MapboxGLLike & {
  on: (event: string, handler: () => void) => void;
  off: (event: string, handler: () => void) => void;
  getZoom: () => number;
  unproject: (at: [number, number]) => { lng: number; lat: number };
  getBounds: () => Record<"getWest" | "getSouth" | "getEast" | "getNorth", () => number>;
  addImage: (id: string, image: ImageData, options: object) => void;
  removeImage: (id: string) => void;
  removeLayer: (id: string) => void;
  removeSource: (id: string) => void;
};

/** The spots there is room for, each with what its price says. */
type Says = ReadonlyMap<DealSpot, object>;
/** The prices of a map: what each level is to say and now shows, the images made, and how to stop the writing under way. */
interface Written {
  readonly spots: Map<DealLevel, readonly DealSpot[]>;
  readonly shown: Map<DealLevel, { of: readonly DealSpot[]; says: Says }>;
  readonly made: Set<string>;
  readonly stop: Map<DealLevel, () => void>;
  /** What stands over the map while it is still. */
  covers: readonly Cover[];
  /** Nothing is written while the map moves: every frame of it is the map's own. */
  moving: boolean;
}
const writtenOn = new WeakMap<MapboxGLLike, Written>();

/** How long, in milliseconds, a frame of the map may be held up by the writing. */
const SLICE = 5;
/** Runs the steps a few at a time, a frame after another, so that the map never stands still; answers how to stop. */
function inFrames(steps: Iterator<unknown>): () => void {
  const run = () => {
    const until = performance.now() + SLICE;
    do if (steps.next().done) return;
    while (performance.now() < until);
    frame = requestAnimationFrame(run);
  };
  let frame = requestAnimationFrame(run);
  return () => cancelAnimationFrame(frame);
}

/** Whether a spot is in sight, or no further beyond than that part of what is. */
function inSight(map: Bridge, beyond: number) {
  const box = map.getBounds();
  const [west, south, east, north] = [box.getWest(), box.getSouth(), box.getEast(), box.getNorth()];
  const [across, down] = [(east - west) * beyond, (north - south) * beyond];
  return ({ at: [lon, lat] }: DealSpot) =>
    lon >= west - across && lon <= east + across && lat >= south - down && lat <= north + down;
}
/** So far beyond what is in sight prices are written too, for a drag to bring in. */
const BEYOND = 0.2;

/** A place in pixels of the whole world at `zoom`. */
const pixelAt = (zoom: number, [lon, lat]: DealSpot["at"]) => {
  const world = 512 * 2 ** zoom;
  const down = 0.5 - Math.asinh(Math.tan((lat * Math.PI) / 180)) / Math.PI / 2;
  return [((lon + 180) / 360) * world, down * world] as const;
};
type Square = readonly [left: number, top: number, right: number, bottom: number];
/** The room of the map no price is seen in. */
const covered = (map: Bridge, covers: readonly Cover[]) =>
  covers.map(({ x, y, width, height }): Square => {
    const { lng, lat } = map.unproject([x, y]);
    const [left, top] = pixelAt(map.getZoom(), [lng, lat]);
    return [left, top, left + width, top + height];
  });
/** Finds a price of a size room at a place of the map at `zoom`, clear of all that is `taken`. */
function roomAt(zoom: number, sides: readonly Side[], taken: readonly Square[]) {
  const [across, down] = OFF;
  return (at: DealSpot["at"], { width, height }: Size): Square | undefined => {
    const [x, y] = pixelAt(zoom, at);
    const corner = {
      center: [x - width / 2, y - height / 2],
      bottom: [x - width / 2, y - down - height],
      top: [x - width / 2, y + down],
      left: [x + across, y - height / 2],
      right: [x - across - width, y - height / 2],
    } as const satisfies Record<Side, readonly [number, number]>;
    return sides
      .map((side): Square => {
        const [left, top] = corner[side];
        return [left, top, left + width, top + height];
      })
      .find(
        ([left, top, right, bottom]) =>
          !taken.some((one) => left < one[2] && right > one[0] && top < one[3] && bottom > one[1]),
      );
  };
}
type Size = Pick<DealWriting, "width" | "height">;
/** No price is smaller. Where not even it has room, none is worded or measured. */
const LEAST: Size = { width: 60, height: 36 };

/** Whether the level is drawn at the zoom: the 읍면동 stay among the parcels. */
const drawnAt = (level: DealLevel, zoom: number) =>
  level === levelAt(zoom) || (level === "legal_dong" && zoom >= PARCEL_ZOOM);

/** Gives the map an image it does not have; answers whether it did. */
function add(map: Bridge, made: Set<string>, name: string): boolean {
  const drawn = made.has(name) ? null : pieceImage(name);
  if (!drawn) return false;
  const { image, ...options } = drawn;
  map.addImage(name, image, options);
  made.add(name);
  return true;
}
/**
 * Writes a level where the map now is, and only what has room: thousands of parcels may be there, and the map would lay out
 * every one before it settles which have room. The prices before stay until those in their place are ready.
 */
function* writing(map: Bridge, level: DealLevel, written: Written) {
  const { spots, made, shown } = written;
  const all = spots.get(level) ?? [];
  const taken = covered(map, written.covers);
  const roomOf = roomAt(map.getZoom(), sidesOf(level), taken);
  const says = new Map<DealSpot, object>();
  for (const spot of all.filter(inSight(map, BEYOND))) {
    yield;
    const tag = roomOf(spot.at, LEAST) && dealWriting(spot.tag());
    const room = tag && roomOf(spot.at, tag);
    if (!room) continue;
    taken.push(room);
    says.set(spot, saysOf(tag));
    for (const name of [tag.plate, ...tag.lines.flat()]) if (add(map, made, name)) yield;
  }
  const before = shown.get(level);
  if (before?.of === all && before.says.size === says.size)
    if ([...says.keys()].every((spot) => before.says.has(spot))) return;
  shown.set(level, { of: all, says });
  const points = all.map((spot, order) => ({
    at: spot.at,
    properties: { id: spot.id, order, ...says.get(spot) },
  }));
  fill(map, sourceOf(level), points);
}

function write(mb: MapboxGLLike, level: DealLevel) {
  const written = writtenOn.get(mb);
  if (!written || written.moving) return;
  const map = mb as Bridge;
  written.stop.get(level)?.();
  if (drawnAt(level, map.getZoom())) {
    written.stop.set(level, inFrames(writing(map, level, written)));
  } else if (written.shown.get(level)?.of !== written.spots.get(level)) {
    // Out of sight what it shows is of another choice: the way back must not begin with it.
    written.shown.delete(level);
    fill(map, sourceOf(level), []);
  }
}

/** This long, in milliseconds, without a move the map is still: two fingers on it start and end a move with each step. */
const STILL = 150;
/** Calls `still` each time the map comes to rest, and `moving` when it leaves it; answers how to stop. */
export function whenStill(mb: MapboxGLLike, still: () => void, moving?: () => void): () => void {
  const map = mb as Bridge;
  let [waiting, resting]: [ReturnType<typeof setTimeout> | undefined, boolean] = [undefined, true];
  const left = () => {
    clearTimeout(waiting);
    if (resting) moving?.();
    resting = false;
  };
  const came = () => {
    clearTimeout(waiting);
    waiting = setTimeout(() => {
      resting = true;
      still();
    }, STILL);
  };
  map.on("movestart", left);
  map.on("moveend", came);
  return () => {
    clearTimeout(waiting);
    map.off("movestart", left);
    map.off("moveend", came);
  };
}

/** Makes room for the prices under the listings; answers how to take them away. */
export function drawDeals(mb: MapboxGLLike): () => void {
  const map = mb as Bridge;
  const written: Written = {
    spots: new Map(),
    shown: new Map(),
    made: new Set(),
    stop: new Map(),
    covers: [],
    moving: false,
  };
  const { made, stop } = written;
  writtenOn.set(mb, written);
  const settled = () => {
    written.moving = false;
    for (const level of DEAL_LEVELS) write(mb, level);
  };
  const moving = () => {
    written.moving = true;
    for (const one of stop.values()) one();
  };
  const unhear = whenStill(mb, settled, moving);
  map.addImage(DEAL_COVER_LAYER_ID, new ImageData(COVER_IMAGE_SIZE, COVER_IMAGE_SIZE), {
    pixelRatio: 1,
  });
  made.add(DEAL_COVER_LAYER_ID);
  const [sources, layers] = [
    [DEAL_COVER_LAYER_ID, ...DEAL_LEVELS.map(sourceOf)],
    [COVER_LAYER, MARK_LAYER, ...PRICE_LAYERS],
  ];
  // The listings are drawn over them even when they come later.
  const above = mb.getLayer?.(LISTING_POINT_TOUCH_LAYER_ID)
    ? LISTING_POINT_TOUCH_LAYER_ID
    : undefined;
  for (const source of sources) mb.addSource?.(source, { type: "geojson", data: EMPTY });
  for (const layer of layers) mb.addLayer?.(layer, above);
  // Unchecked: the check asks for the letters Naver's style does not have, and an image needs none.
  for (const id of DEAL_PRESS_LAYER_IDS)
    mb.setLayoutProperty?.(id, "text-field", SAYS, { validate: false });
  return () => {
    writtenOn.delete(mb);
    unhear();
    moving();
    for (const { id } of layers) if (mb.getLayer?.(id)) map.removeLayer(id);
    for (const source of sources) if (mb.getSource?.(source)) map.removeSource(source);
    for (const id of made) map.removeImage(id);
  };
}

function fill(
  mb: MapboxGLLike,
  id: string,
  points: readonly { readonly at: readonly [number, number]; readonly properties: object }[],
) {
  const source = mb.getSource?.(id) as { setData?: (data: unknown) => void } | undefined;
  source?.setData?.({
    type: "FeatureCollection",
    features: points.map(({ at, properties }) => ({
      type: "Feature",
      properties,
      geometry: { type: "Point", coordinates: at },
    })),
  });
}

/** Writes `spots` in place of the level's before. The first of them takes its place first. */
export function fillDeals(mb: MapboxGLLike, level: DealLevel, spots: readonly DealSpot[]): void {
  writtenOn.get(mb)?.spots.set(level, spots);
  write(mb, level);
}

export interface Cover {
  readonly x: number;
  readonly y: number;
  readonly width: number;
  readonly height: number;
}
/** The squares, by their middles, that hide what `cover` does: as wide as its short side, along its long one. */
export function squaresOver({
  x,
  y,
  width,
  height,
}: Cover): { x: number; y: number; side: number }[] {
  const side = Math.min(width, height);
  if (side < 1) return [];
  const across = Math.ceil(width / side);
  const down = Math.ceil(height / side);
  const middle = (from: number, long: number, nth: number, of: number) =>
    from + side / 2 + (of > 1 ? ((long - side) * nth) / (of - 1) : 0);
  return Array.from({ length: across * down }, (_, nth) => ({
    x: middle(x, width, nth % across, across),
    y: middle(y, height, Math.floor(nth / across), down),
    side,
  }));
}

/** Keeps the prices from under `covers`, in pixels of the map as it now stands. */
export function coverDeals(mb: MapboxGLLike, covers: readonly Cover[]): void {
  const [map, written] = [mb as Bridge, writtenOn.get(mb)];
  const points = covers.flatMap(squaresOver).map(({ x, y, side }) => {
    const { lng, lat } = map.unproject([x, y]);
    return { at: [lng, lat] as const, properties: { side } };
  });
  fill(mb, DEAL_COVER_LAYER_ID, points);
  if (!written || written.moving || JSON.stringify(written.covers) === JSON.stringify(covers))
    return;
  written.covers = covers;
  for (const level of DEAL_LEVELS) write(mb, level);
}

export interface PressedDeal {
  readonly level: DealLevel;
  /** The parcel's PNU, or the region's code. */
  readonly id: string;
  readonly at: readonly [lon: number, lat: number];
}

/** The price a press at `point` landed on, none under a listing. */
export function dealAt(mb: MapboxGLLike, point: unknown): PressedDeal | undefined {
  const drawn = (ids: readonly string[]) => {
    const layers = ids.filter((id) => mb.getLayer?.(id));
    return (layers.length > 0 && mb.queryRenderedFeatures?.(point, { layers })) || [];
  };
  if (drawn(LISTING_PRESS_LAYER_IDS).length > 0) return undefined;
  const [hit] = drawn(DEAL_PRESS_LAYER_IDS) as readonly {
    readonly source: string;
    readonly properties: { readonly id: string };
    readonly geometry: { readonly coordinates: readonly [number, number] };
  }[];
  const level = DEAL_LEVELS.find((one) => sourceOf(one) === hit?.source);
  return hit && level && { level, id: hit.properties.id, at: hit.geometry.coordinates };
}

const WORLD = 2 ** PARCEL_ZOOM;
/** The squares (`x/y` of a web map's zoom 14) the box holds a part of. */
export function squaresIn(west: number, south: number, east: number, north: number): string[] {
  const across = (lon: number) => Math.floor(((lon + 180) / 360) * WORLD);
  const down = (lat: number) => {
    const angle = (lat * Math.PI) / 180;
    return Math.floor(((1 - Math.asinh(Math.tan(angle)) / Math.PI) / 2) * WORLD);
  };
  const [left, right, top, bottom] = [across(west), across(east), down(north), down(south)];
  const squares: string[] = [];
  for (let x = left; x <= right; x++) for (let y = top; y <= bottom; y++) squares.push(`${x}/${y}`);
  return squares;
}
