// @vitest-environment node
import { describe, expect, it, vi } from "vitest";
import {
  type ListingPoint,
  type MapboxGLLike,
  registerListingClick,
} from "@/lib/map/listing-map-runtime";
import {
  COUNT_IMAGE_PREFIX,
  drawListings,
  LISTING_POINT_LAYER_ID,
  LISTING_POINT_SOURCE_ID,
} from "@/lib/map/listing-points";

const TILES = "https://api.example.test/v1/listings/tiles/{z}/{x}/{y}";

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
    expect(layers.map((layer) => layer["source-layer"])).toEqual(["listings", "listings"]);
    expect(layers[0]?.id).toBe(LISTING_POINT_LAYER_ID);

    drawListings(mb, `${TILES}?filter=x`);
    expect(setTiles).toHaveBeenCalledExactlyOnceWith([`${TILES}?filter=x`]);
    expect(layers).toHaveLength(2);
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

describe("a click on a point", () => {
  it("hands on the listing, the parcel or the place it stands for", () => {
    let click: ((e: unknown) => void) | undefined;
    const clicked: ListingPoint[] = [];
    const on = (_event: string, _layer: string, handler: (e: unknown) => void) => {
      click = handler;
    };
    registerListingClick({ on }, (point) => clicked.push(point));
    const at = { lng: 10, lat: 20 };
    click?.({ lngLat: at, features: [{ properties: { count: 1, listing_id: "l", pnu: "p" } }] });
    click?.({ lngLat: at, features: [{ properties: { count: 3, pnu: "p" } }] });
    click?.({ lngLat: at, features: [{ properties: { count: 9 } }] });
    click?.({ lngLat: at, features: [] });
    expect(clicked).toEqual([
      { listingId: "l", pnu: "p", at },
      { listingId: undefined, pnu: "p", at },
      { listingId: undefined, pnu: undefined, at },
    ]);
  });
});
