import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  coverDeals,
  DEAL_PRESS_LAYER_IDS,
  dealAt,
  drawDeals,
  fillDeals,
  levelAt,
  squaresIn,
  squaresOver,
} from "@/lib/map/deal-prices";
import type { MapboxGLLike } from "@/lib/map/listing-map-runtime";
import { LISTING_POINT_TOUCH_LAYER_ID, tagsFrom } from "@/lib/map/listing-points";

vi.mock("@/lib/map/deal-images", () => ({
  LINE: 14,
  dealWriting: ({ value }: { value: string }) => ({
    width: 80,
    height: 36,
    plate: "plate",
    lines: [[...value], ["below"]],
  }),
  pieceImage: () => ({ image: {}, pixelRatio: 1 }),
}));

beforeEach(
  () =>
    void vi.useFakeTimers({
      toFake: ["requestAnimationFrame", "cancelAnimationFrame", "setTimeout", "clearTimeout"],
    }),
);
afterEach(() => void vi.useRealTimers());

/** 층과 원천을 적어 두는 지도. 127.123, 36.123 의 둘레를 보여 준다. */
function mapOf(first: string[] = []) {
  const layers = [...first];
  const sources = new Map<string, { setData: (data: unknown) => void }>();
  const on = new Map<string, unknown>();
  const images = new Set<string>();
  const mb = {
    layers,
    sources,
    on: (event: string, handler: unknown) => on.set(event, handler),
    off: (event: string, handler: unknown) => on.get(event) === handler && on.delete(event),
    heard: on,
    getLayer: (id: string) => (layers.includes(id) ? {} : undefined),
    getSource: (id: string) => sources.get(id),
    addSource: (id: string) => sources.set(id, { setData: vi.fn() }),
    addLayer: ({ id }: { id: string }, before?: string) =>
      layers.splice(before ? layers.indexOf(before) : layers.length, 0, id),
    removeLayer: (id: string) => layers.splice(layers.indexOf(id), 1),
    removeSource: (id: string) => sources.delete(id),
    setLayoutProperty: () => {},
    images,
    getZoom: () => 15,
    getBounds: () => ({
      getWest: () => 127.123 - 0.003,
      getSouth: () => 36.12,
      getEast: () => 127.123 + 0.007,
      getNorth: () => 36.13,
    }),
    addImage: (id: string) => images.add(id),
    removeImage: (id: string) => images.delete(id),
    setLayerZoomRange: vi.fn(),
  };
  return mb;
}
const as = (mb: unknown) => mb as MapboxGLLike;

describe("the prices on the map", () => {
  it("stand under the listings, and leave nothing behind when taken away", () => {
    const mb = mapOf(["parcels", LISTING_POINT_TOUCH_LAYER_ID]);
    const undo = drawDeals(as(mb));
    expect(mb.layers.at(-1)).toBe(LISTING_POINT_TOUCH_LAYER_ID);
    expect(mb.layers).toEqual(expect.arrayContaining(DEAL_PRESS_LAYER_IDS));
    undo();
    expect(mb.layers).toEqual(["parcels", LISTING_POINT_TOUCH_LAYER_ID]);
    expect([mb.sources.size, mb.heard.size]).toEqual([0, 0]);
  });

  it("are drawn where the listings are not there yet", () => {
    const mb = mapOf(["parcels"]);
    drawDeals(as(mb));
    expect(mb.layers.length).toBeGreaterThan(DEAL_PRESS_LAYER_IDS.length);
  });

  it("take their places in the order given", () => {
    const mb = mapOf();
    drawDeals(as(mb));
    fillDeals(as(mb), "parcel", [spotOf("new"), spotOf("old")]);
    vi.runAllTimers();
    expect(mb.sources.get("deal-parcel")?.setData).toHaveBeenCalledWith(
      expect.objectContaining({
        features: ["new", "old"].map((id, order) =>
          expect.objectContaining({ properties: expect.objectContaining({ id, order }) }),
        ),
      }),
    );
  });

  it("are written only where the map is and there is room", () => {
    const mb = mapOf();
    drawDeals(as(mb));
    const [kept, gone, afar] = [
      spotOf("kept"),
      spotOf("gone"),
      spotOf("afar", [127.123 + 0.4, 36.123]),
    ];
    // On one place there is room for two: over it and under it.
    const crowd = ["1", "2"].map((id) => spotOf(id, [127.123 + 0.005, 36.128]));
    const late = spotOf("late", [127.123 + 0.005, 36.128]);
    fillDeals(as(mb), "parcel", [kept, gone, afar, ...crowd, late]);
    expect(kept.tag).not.toHaveBeenCalled();
    vi.runAllTimers();
    const [written, bare] = [
      { kept: SAID, gone: SAID, 1: SAID, 2: SAID },
      { afar: {}, late: {} },
    ];
    expect(saidIn(mb)).toEqual({ ...written, ...bare });
    expect(afar.tag).not.toHaveBeenCalled();
  });

  it("are of images every price shares, given to the map once", () => {
    const mb = mapOf();
    const given = vi.spyOn(mb, "addImage");
    drawDeals(as(mb));
    fillDeals(as(mb), "parcel", [spotOf("one"), spotOf("two", [127.123 + 0.005, 36.128])]);
    vi.runAllTimers();
    expect(mb.images).toEqual(new Set(["deal-cover", "plate", "3", "억", "below"]));
    expect(given).toHaveBeenCalledTimes(mb.images.size);
  });

  it("wait while the map moves", () => {
    const mb = mapOf();
    drawDeals(as(mb));
    fillDeals(as(mb), "parcel", [spotOf("one")]);
    (mb.heard.get("movestart") as () => void)();
    fillDeals(as(mb), "parcel", [spotOf("one")]);
    vi.runAllTimers();
    expect(mb.sources.get("deal-parcel")?.setData).not.toHaveBeenCalled();
    (mb.heard.get("moveend") as () => void)();
    vi.runAllTimers();
    expect(saidIn(mb)).toEqual({ one: SAID });
  });

  it("stay as they are until those in their place are ready, and a choice made meanwhile wins", () => {
    const mb = mapOf();
    drawDeals(as(mb));
    const said = mb.sources.get("deal-parcel")?.setData;
    fillDeals(as(mb), "parcel", [spotOf("first")]);
    expect(said).not.toHaveBeenCalled();
    fillDeals(as(mb), "parcel", [spotOf("second")]);
    vi.runAllTimers();
    expect(saidIn(mb)).toEqual({ second: SAID });
    expect(said).toHaveBeenCalledTimes(1);
  });

  it("of a level out of sight are taken off when the choice changes", () => {
    const mb = mapOf();
    drawDeals(as(mb));
    fillDeals(as(mb), "sigungu", [spotOf("99999")]);
    vi.runAllTimers();
    expect(mb.images).toEqual(new Set(["deal-cover"]));
    expect(mb.sources.get("deal-sigungu")?.setData).toHaveBeenLastCalledWith(
      expect.objectContaining({ features: [] }),
    );
  });
});
const spotOf = (id: string, at: readonly [number, number] = [127.123, 36.123]) => ({
  id,
  at,
  tag: vi.fn(() => ({ what: "", value: "3억", below: "98.03", age: 0 }) as const),
});
/** What each spot the level now has says, by its id. */
const saidIn = (mb: ReturnType<typeof mapOf>) => {
  const last = vi.mocked(mb.sources.get("deal-parcel")?.setData ?? vi.fn()).mock.lastCall?.[0] as
    | { features: { properties: Record<string, string> }[] }
    | undefined;
  return Object.fromEntries(
    last?.features.map(({ properties: { id, order: _, ...says } }) => [id, says]) ?? [],
  );
};
const SAID = { plate: "plate", "0.0": "3", "0.1": "억", "1.0": "below" };

describe("what stands over the map", () => {
  it("is hidden whole by squares, along its long side", () => {
    const row = squaresOver({ x: 10, y: 20, width: 100, height: 40 });
    expect(row).toEqual([
      { x: 30, y: 40, side: 40 },
      { x: 60, y: 40, side: 40 },
      { x: 90, y: 40, side: 40 },
    ]);
    const column = squaresOver({ x: 0, y: 0, width: 40, height: 80 });
    expect(column.map(({ y }) => y)).toEqual([20, 60]);
    expect(squaresOver({ x: 0, y: 0, width: 0, height: 700 })).toEqual([]);
  });

  it("is kept clear where it now is on the ground, and let go when nothing is over it", () => {
    const mb = { ...mapOf(), unproject: ([x, y]: number[]) => ({ lng: x, lat: y }) };
    drawDeals(as(mb));
    const said = mb.sources.get("deal-cover")?.setData;
    coverDeals(as(mb), [{ x: 0, y: 0, width: 40, height: 40 }]);
    expect(said).toHaveBeenLastCalledWith(
      expect.objectContaining({
        features: [
          expect.objectContaining({
            properties: { side: 40 },
            geometry: { type: "Point", coordinates: [20, 20] },
          }),
        ],
      }),
    );
    coverDeals(as(mb), []);
    expect(said).toHaveBeenLastCalledWith(expect.objectContaining({ features: [] }));
  });

  it("takes the place of a price, which is written once the place is clear", () => {
    const mb = { ...mapOf(), unproject: () => ({ lng: 127.123 - 0.003, lat: 36.13 }) };
    drawDeals(as(mb));
    coverDeals(as(mb), [{ x: 0, y: 0, width: 4000, height: 4000 }]);
    fillDeals(as(mb), "parcel", [spotOf("one")]);
    vi.runAllTimers();
    expect(saidIn(mb)).toEqual({ one: {} });
    coverDeals(as(mb), []);
    vi.runAllTimers();
    expect(saidIn(mb)).toEqual({ one: SAID });
  });
});

describe("a press on the map", () => {
  const hit = {
    source: "deal-legal_dong",
    properties: { id: "99999005" },
    geometry: { coordinates: [127.123, 36.123] },
  };
  const pressed = (listing: boolean) => {
    const mb = mapOf([LISTING_POINT_TOUCH_LAYER_ID]);
    drawDeals(as(mb));
    const queryRenderedFeatures = (_: unknown, { layers }: { layers: string[] }) =>
      layers.includes(LISTING_POINT_TOUCH_LAYER_ID) ? (listing ? [{}] : []) : [hit];
    return dealAt(as({ ...mb, queryRenderedFeatures }), { x: 1, y: 1 });
  };

  it("lands on the price there, and on none where a listing is", () => {
    expect(pressed(false)).toEqual({ level: "legal_dong", id: "99999005", at: [127.123, 36.123] });
    expect(pressed(true)).toBeUndefined();
  });
});

it("goes from the 시군구 to the 동 to the parcels as the map comes near", () => {
  expect([6, 11, 13.9, 14, 18].map(levelAt)).toEqual([
    "sigungu",
    "legal_dong",
    "legal_dong",
    "parcel",
    "parcel",
  ]);
});

it("asks for every square of the map in sight, and for no other", () => {
  expect(squaresIn(127.123, 36.123, 127.123, 36.123)).toEqual(["13977/6426"]);
  expect(squaresIn(127.123 - 0.013, 36.115, 127.123 + 0.007, 36.13)).toHaveLength(4);
});

it("keeps the tags of the many listings back until near, and never adds what is not drawn", () => {
  const mb = mapOf(["listing-points-tag"]);
  tagsFrom(as(mb), 14);
  expect(mb.setLayerZoomRange.mock.calls.every(([id]) => mb.layers.includes(id))).toBe(true);
  expect(mb.setLayerZoomRange).toHaveBeenCalledWith(expect.any(String), 14, 24);
});
