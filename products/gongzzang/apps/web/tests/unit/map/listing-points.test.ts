// @vitest-environment node
import { describe, expect, it, vi } from "vitest";
import type { TagWords } from "@/lib/map/listing-images";
import { type MapboxGLLike, registerListingClick } from "@/lib/map/listing-map-runtime";
import {
  drawKept,
  drawListings,
  drawOpened,
  LISTING_OPENED_SOURCE_ID,
  LISTING_POINT_SOURCE_ID,
  LISTING_PRESS_LAYER_IDS,
  measureTags,
  moveToSee,
  nearestListing,
} from "@/lib/map/listing-points";

const TILES = "https://api.example.test/v1/listings/tiles/{z}/{x}/{y}";

const WORDS: TagWords = {
  category: { factory: "공장", warehouse: "창고", land: "토지" },
  price: { sale: "매", rent: "월", deposit: "보증금" },
};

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
    const tag = { ...dot("tagged", 90), layer: { id: "listing-points-tag" } };
    expect(nearestListing([dot("near", 12), tag], { x: 10, y: 0 }, project)).toMatchObject({
      listingId: "tagged",
    });
    expect(nearestListing([], { x: 0, y: 0 }, project)).toBeUndefined();
  });
});

describe("a listing whose tag is drawn", () => {
  /** The map with a tag of each listing drawn `[x, y]` off it. */
  const mapOf = (tags: Map<string, readonly [number, number]>) => {
    let rest: (() => void) | undefined;
    let drawn = false;
    const setFeatureState = vi.fn();
    const hits = [...Array(3).keys()];
    const mb = {
      on: (event: string, handler: unknown) => {
        if (event === "idle") rest = handler as typeof rest;
      },
      addSource: () => {
        drawn = true;
      },
      getLayer: () => ({}),
      // The kept listings are not on the map.
      getSource: (id: string) => (drawn && id === LISTING_POINT_SOURCE_ID ? {} : undefined),
      project: ([x, y]: [number, number]) => ({ x, y }),
      queryRenderedFeatures: (at?: readonly [number, number]) =>
        hits
          .map((n) => ({ id: "abc"[n] ?? "", home: [n * 1000, 0] as const }))
          .filter(({ id, home }) => {
            const off = tags.get(id);
            if (!off || !at) return off !== undefined;
            return (
              Math.abs(home[0] + off[0] - at[0]) < 15 && Math.abs(home[1] + off[1] - at[1]) < 15
            );
          })
          .map(({ id, home }) => ({
            geometry: { coordinates: home },
            properties: { listing_id: id },
          })),
      setFeatureState,
    } as unknown as MapboxGLLike;
    drawListings(mb, TILES, WORDS);
    const said = (act = () => rest?.()) => {
      setFeatureState.mockClear();
      act();
      return setFeatureState.mock.calls.map(([of, state]) => [of.id, state]);
    };
    return { mb, said, setFeatureState };
  };

  it("shows no dot while the tag is there, and the tail on the side the tag stands", () => {
    const tags = new Map<string, readonly [number, number]>([
      ["a", [0, -25]],
      ["b", [30, 0]],
    ]);
    const { said, setFeatureState } = mapOf(tags);
    expect(said()).toEqual([
      ["a", { tagged: "bottom" }],
      ["b", { tagged: "left" }],
    ]);
    expect(said()).toEqual([]);
    tags.delete("a");
    tags.set("b", [0, 25]);
    expect(said()).toEqual([
      ["a", { tagged: "" }],
      ["b", { tagged: "top" }],
    ]);
    expect(setFeatureState.mock.lastCall?.[0]).toMatchObject({ sourceLayer: "listings" });
  });

  it("gives way to its own tag as the opened one, and comes back", () => {
    const { mb, said } = mapOf(new Map());
    let back = () => {};
    expect(
      said(() => {
        back = drawOpened(mb, [{ id: "a", at: [127.123, 36.123], tag: { deal_type: "sale" } }]);
      }),
    ).toEqual([["a", { opened: true }]]);
    expect(said(back)).toEqual([["a", { opened: false }]]);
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

    drawListings(mb, TILES, WORDS);
    expect(sources.get(LISTING_POINT_SOURCE_ID)).toMatchObject({ type: "vector", tiles: [TILES] });
    expect(layers.map((layer) => layer.source)).toEqual([
      ...Array(7).fill(LISTING_POINT_SOURCE_ID),
      ...Array(3).fill(LISTING_OPENED_SOURCE_ID),
    ]);

    drawListings(mb, `${TILES}?filter=x`, WORDS);
    expect(setTiles).toHaveBeenCalledExactlyOnceWith([`${TILES}?filter=x`]);
    expect(layers).toHaveLength(10);
  });

  it("makes the images it is asked for by name, and of no other name", () => {
    const image = {};
    const written: string[] = [];
    const context = new Proxy<Record<string, unknown>>(
      {
        measureText: (text: string) => ({ width: text.length * 10 }),
        getImageData: () => image,
        fillText: (text: string) => written.push(text),
      },
      { get: (own, name: string) => own[name] ?? (() => undefined) },
    );
    vi.stubGlobal("window", { devicePixelRatio: 3 });
    vi.stubGlobal("document", { createElement: () => ({ getContext: () => context }) });
    const handlers = new Map<string, (e: unknown) => void>();
    const addImage = vi.fn();
    const on = (event: string, handler: unknown) => {
      handlers.set(event, handler as (e: unknown) => void);
    };
    drawListings({ on, addImage } as MapboxGLLike, TILES, WORDS);
    const asks = (id: string) => {
      written.length = 0;
      handlers.get("styleimagemissing")?.({ id });
      return written.join(" ");
    };

    asks("someone-elses");
    expect(addImage).not.toHaveBeenCalled();
    expect(asks("listing-count-12")).toBe("12");
    expect(addImage).toHaveBeenCalledWith("listing-count-12", image, { pixelRatio: 3 });
    // A letter is an image every tag shares; a tag's box stretches around them.
    expect(asks("listing-letter||price|38")).toBe("38");
    expect(asks("listing-letter|on|what|공장")).toBe("공장");
    asks("listing-plate");
    expect(addImage).toHaveBeenLastCalledWith(
      "listing-plate",
      image,
      expect.objectContaining({ stretchX: [[34.5, 43.5]], stretchY: [[33, 45]] }),
    );
    vi.unstubAllGlobals();
  });
});

describe("the room on the map", () => {
  it("is a listing's before it is a shop's: the dots', then the tags'", () => {
    const first = new Map<unknown, number>();
    const mb = {
      getSource: () => undefined,
      addSource: () => {},
      addLayer: ({ id, layout }: Record<string, unknown>) =>
        void first.set(id, (layout as Record<string, number>)?.["symbol-placement-priority"] ?? 0),
    };
    drawListings(mb, TILES, WORDS);
    drawKept(mb, []);
    // The most that a name of Naver's own has.
    const SHOP = 1e8;
    for (const source of [LISTING_POINT_SOURCE_ID, "listing-kept"]) {
      const [dot = 0, tag = 0] = ["dot", "tag"].map((part) => first.get(`${source}-${part}`));
      expect(tag).toBeGreaterThan(SHOP);
      expect(dot).toBeGreaterThan(tag);
      expect(dot).toBeLessThan(1e10);
    }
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
    drawListings(mb, TILES, WORDS);
    const tiles = [...layers.values()].filter(({ source }) => source === LISTING_POINT_SOURCE_ID);

    drawKept(mb, [
      { id: "l", at: [127.123, 36.123], tag: { deal_type: "sale", sale_price_krw: 1 } },
    ]);
    expect(tiles.map(({ id }) => shown.get(String(id)))).toEqual(Array(7).fill("none"));
    expect(setData.mock.lastCall?.[0].features).toEqual([
      {
        type: "Feature",
        properties: { count: 1, listing_id: "l", deal_type: "sale", sale_price_krw: 1 },
        geometry: { type: "Point", coordinates: [127.123, 36.123] },
      },
    ]);
    // A GeoJSON source has no layers of its own to name.
    const kept = [...layers.values()].filter(({ source }) => source === "listing-kept");
    expect(kept).toHaveLength(7);
    for (const layer of kept) expect(layer).not.toHaveProperty("source-layer");

    measureTags(mb, WORDS, true);
    const tag = (id: string) => JSON.stringify(shown.get(id));
    expect(tag("listing-kept-tag")).toContain('"listing-letter||what|","평"');
    expect(tag("listing-opened-tag")).toContain('"listing-letter|on|what|","평"');
    measureTags(mb, WORDS, false);
    expect(tag("listing-kept-tag")).toContain('"listing-letter||what|","㎡"');

    drawKept(mb, null);
    expect(tiles.map(({ id }) => shown.get(String(id)))).toEqual(Array(7).fill("visible"));
    expect(setData.mock.lastCall?.[0].features).toEqual([]);
  });
});

describe("a press on a listing", () => {
  it("hands on the listing, the parcel or the place it stands for, once", () => {
    let press: ((e: unknown) => void) | undefined;
    let under: unknown[] = [];
    const hit = vi.fn();
    const mb = {
      on: (_event: string, handler: unknown) => {
        press = handler as typeof press;
      },
      // The kept listings are not drawn: a map asked of a layer it has not refuses.
      getLayer: (id: string) => (id.startsWith("listing-kept") ? undefined : {}),
      queryRenderedFeatures: vi.fn(() => under),
    };
    registerListingClick(mb as MapboxGLLike, hit);
    const at = { lng: 10, lat: 20 };
    const point = { x: 1, y: 2 };
    for (const properties of [
      { count: 1, listing_id: "l", pnu: "p" },
      { count: 3, pnu: "p" },
      { count: 9 },
    ]) {
      under = [{ properties }];
      press?.({ lngLat: at, point });
    }
    under = [];
    press?.({ lngLat: at, point });
    expect(hit.mock.calls).toEqual([
      [{ listingId: "l", pnu: "p" }, at],
      [{ listingId: undefined, pnu: "p" }, at],
      [{ listingId: undefined, pnu: undefined }, at],
    ]);
    expect(mb.queryRenderedFeatures).toHaveBeenCalledWith(point, {
      layers: LISTING_PRESS_LAYER_IDS.filter((id) => !id.startsWith("listing-kept")),
    });
  });
});
