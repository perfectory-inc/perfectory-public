// @vitest-environment node
import { describe, expect, it, vi } from "vitest";
import { type MapboxGLLike, registerListingClick } from "@/lib/map/listing-map-runtime";
import {
  COUNT_IMAGE_PREFIX,
  drawKept,
  drawListings,
  LISTING_OPENED_SOURCE_ID,
  LISTING_POINT_SOURCE_ID,
  moveToSee,
  nearestListing,
} from "@/lib/map/listing-points";

const TILES = "https://api.example.test/v1/listings/tiles/{z}/{x}/{y}";

const dot = (listing_id: string, x: number) => ({
  geometry: { coordinates: [x, 0] },
  properties: { listing_id },
});
const project = (at: unknown) => ({ x: (at as number[])[0] ?? 0, y: 0 });

describe("the opened listing's dot", () => {
  it.each([
    ["is seen", { x: 300, y: 200 }, null],
    ["is under the panel", { x: 700, y: 200 }, { x: 480, y: -50 }],
    ["is off the map", { x: 100, y: -4000 }, { x: -120, y: -4250 }],
    ["is cut by the edge", { x: 5, y: 200 }, { x: -215, y: -50 }],
  ])("moves the map only when it is not seen: it %s", (_, dot, move) => {
    expect(moveToSee(dot, 440, 500)).toEqual(move);
  });
});

describe("a press near listing dots", () => {
  it("opens the nearest one, whatever order they are drawn in", () => {
    expect(
      nearestListing([dot("far", 30), dot("near", 12)], { x: 10, y: 0 }, project),
    ).toMatchObject({ listingId: "near" });
    expect(
      nearestListing([dot("near", 12), dot("far", 30)], { x: 10, y: 0 }, project),
    ).toMatchObject({ listingId: "near" });
  });

  it("opens the top one when the map cannot say where they are, and nothing where there is none", () => {
    expect(nearestListing([dot("top", 30), dot("under", 12)], undefined, undefined)).toMatchObject({
      listingId: "top",
    });
    expect(nearestListing([], { x: 0, y: 0 }, project)).toBeUndefined();
  });
});

describe("drawListings", () => {
  it("draws the tiles once, then points the same source at other tiles", () => {
    const setTiles = vi.fn();
    const sources = new Map<string, Record<string, unknown>>();
    const layers: Array<Record<string, unknown>> = [];
    const mb = {
      getSource: (id: string) => (sources.has(id) ? { setTiles } : undefined),
      addSource: (id: string, source: Record<string, unknown>) => void sources.set(id, source),
      addLayer: (layer: Record<string, unknown>) => void layers.push(layer),
    };

    drawListings(mb, TILES);
    expect(sources.get(LISTING_POINT_SOURCE_ID)).toMatchObject({ type: "vector", tiles: [TILES] });
    expect(layers.map((layer) => layer.source)).toEqual([
      ...Array(3).fill(LISTING_POINT_SOURCE_ID),
      LISTING_OPENED_SOURCE_ID,
    ]);

    drawListings(mb, `${TILES}?filter=x`);
    expect(setTiles).toHaveBeenCalledExactlyOnceWith([`${TILES}?filter=x`]);
    expect(layers).toHaveLength(4);
  });

  it("makes the image of a count it is asked for, and of no other name", () => {
    const image = { width: 80, height: 32 };
    const context = { fillText: vi.fn(), getImageData: () => image };
    vi.stubGlobal("document", { createElement: () => ({ getContext: () => context }) });
    const handlers = new Map<string, (e: unknown) => void>();
    const addImage = vi.fn();
    const on = (event: string, handler: unknown) => {
      handlers.set(event, handler as (e: unknown) => void);
    };
    drawListings({ on, addImage } as MapboxGLLike, TILES);

    handlers.get("styleimagemissing")?.({ id: "someone-elses" });
    expect(addImage).not.toHaveBeenCalled();
    handlers.get("styleimagemissing")?.({ id: `${COUNT_IMAGE_PREFIX}12` });
    expect(context.fillText).toHaveBeenCalledWith("12", 40, 16);
    expect(addImage).toHaveBeenCalledWith(`${COUNT_IMAGE_PREFIX}12`, image, { pixelRatio: 2 });
    vi.unstubAllGlobals();
  });
});

describe("drawKept", () => {
  it("shows the kept listings alone, each a dot that opens it, and gives the tiles' back", () => {
    const setData = vi.fn();
    const shown = new Map<string, unknown>();
    const layers = new Map<string, Record<string, unknown>>();
    const sources = new Set<string>();
    const mb = {
      getSource: (id: string) => (sources.has(id) ? { setData } : undefined),
      addSource: (id: string) => void sources.add(id),
      getLayer: (id: string) => layers.get(id),
      addLayer: (layer: Record<string, unknown>) => void layers.set(String(layer.id), layer),
      setLayoutProperty: (id: string, _: string, value: unknown) => void shown.set(id, value),
    };
    drawListings(mb, TILES);
    const tiles = [...layers.values()].filter(({ source }) => source === LISTING_POINT_SOURCE_ID);

    drawKept(mb, [{ id: "l", at: [127.123, 36.123] }]);
    expect(tiles.map(({ id }) => shown.get(String(id)))).toEqual(["none", "none", "none"]);
    expect(setData.mock.lastCall?.[0].features).toEqual([
      {
        type: "Feature",
        properties: { count: 1, listing_id: "l" },
        geometry: { type: "Point", coordinates: [127.123, 36.123] },
      },
    ]);
    // A GeoJSON source has no layers of its own to name.
    const kept = [...layers.values()].filter(({ source }) => source === "listing-kept");
    expect(kept).toHaveLength(2);
    for (const layer of kept) expect(layer).not.toHaveProperty("source-layer");

    drawKept(mb, null);
    expect(tiles.map(({ id }) => shown.get(String(id)))).toEqual(Array(3).fill("visible"));
    expect(setData.mock.lastCall?.[0].features).toEqual([]);
  });
});

describe("a press on a dot", () => {
  it("hands on the listing, the parcel or the place it stands for", () => {
    let press: ((e: unknown) => void) | undefined;
    const hit = vi.fn();
    const on = (_event: string, _layer: string, handler: (e: unknown) => void) => {
      press = handler;
    };
    registerListingClick({ on }, hit);
    const at = { lng: 10, lat: 20 };
    press?.({ lngLat: at, features: [{ properties: { count: 1, listing_id: "l", pnu: "p" } }] });
    press?.({ lngLat: at, features: [{ properties: { count: 3, pnu: "p" } }] });
    press?.({ lngLat: at, features: [{ properties: { count: 9 } }] });
    press?.({ lngLat: at, features: [] });
    expect(hit.mock.calls).toEqual([
      [{ listingId: "l", pnu: "p" }, at],
      [{ listingId: undefined, pnu: "p" }, at],
      [{ listingId: undefined, pnu: undefined }, at],
    ]);
  });
});
