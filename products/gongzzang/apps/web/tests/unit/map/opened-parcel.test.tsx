import { QueryClient, QueryClientProvider, useQuery } from "@tanstack/react-query";
import { renderHook, waitFor } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { bringToSight } from "@/lib/map/bring-to-sight";
import { useOpenedParcel, useOpenedRegion, usePressInSight } from "@/lib/map/use-opened-parcel";
import type { PanelStackEntry } from "@/lib/panel/types";
import { parcelQuery } from "@/lib/parcels/parcel";
import { complexPointKey } from "@/lib/search/data-api";
import { useMapStore } from "@/stores/map";
import { parcel, placeOf } from "@/tests/parcels";

const NOW = "9999900501107370000";
const BEFORE = "9999900502107370000";
/** A map 1,000 pixels wide at `zoom`, whose pixels are its coordinates, and what it was told. */
const mapAt = (zoom: number) => {
  const told: unknown[] = [];
  const map = {
    getZoom: () => zoom,
    getProjection: () => ({
      fromCoordToOffset: ({ lat, lon }: { lat: number; lon: number }) => ({ x: lon, y: lat }),
      fromOffsetToCoord: ({ x, y }: { x: number; y: number }) => [x, y],
    }),
    panTo: (at: unknown) => told.push(["pan", at]),
    morph: (at: unknown, closer: number) => told.push(["morph", at, closer]),
  };
  return { map: map as unknown as naver.maps.Map, told };
};
let container: HTMLElement;

beforeEach(() => {
  const LatLng = class {
    constructor(
      readonly lat: number,
      readonly lon: number,
    ) {}
  };
  const Point = class {
    constructor(
      readonly x: number,
      readonly y: number,
    ) {}
  };
  vi.stubGlobal("naver", { maps: { LatLng, Point } });
  // A panel covers the map up to 400.
  document.body.innerHTML = '<main class="board"><div></div><div class="board__slot"></div></main>';
  const [map, slot] = document.querySelectorAll<HTMLElement>(".board > div");
  if (!map || !slot) throw new Error("no board");
  map.getBoundingClientRect = () => new DOMRect(0, 0, 1000, 800);
  slot.getBoundingClientRect = () => new DOMRect(0, 0, 400, 800);
  container = map;
});
afterEach(() => {
  document.body.replaceChildren();
  vi.unstubAllGlobals();
});

/**
 * Opens `pnu` on a map at `zoom`, asked for with `answer`; `press` is a press on the map before it, and `built` says
 * whether the map is there already.
 */
function open(
  pnu: string,
  answer: (url: string) => Response,
  { zoom = 8, press = false, built = true } = {},
) {
  vi.stubGlobal("fetch", async (url: string | URL) => answer(String(url)));
  const { map, told } = mapAt(zoom);
  const marked: unknown[] = [];
  const mapbox = {
    getLayer: (id: string) => (id === "parcels-opened" ? {} : undefined),
    setFilter: (_: string, filter: unknown[] | null) => {
      marked.push((filter as [unknown, unknown, [string, string[]]])[2][1]);
    },
  };
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const wrapper = ({ children }: { children: ReactNode }) => (
    <QueryClientProvider client={client}>{children}</QueryClientProvider>
  );
  let there = built;
  const bring = (at: { lat: number; lon: number }, closer?: number) => {
    if (there) bringToSight(map, container, at, closer);
  };
  const { result, rerender } = renderHook(
    ({ opened }: { opened: string | undefined }) => {
      // Its panel asks for the parcel too, and does not wait for the map.
      useQuery({ ...parcelQuery(opened ?? ""), enabled: opened !== undefined });
      return useOpenedParcel(opened ? [opened] : [], there ? mapbox : null, bring);
    },
    { wrapper, initialProps: { opened: undefined as string | undefined } },
  );
  const build = () => {
    there = true;
    rerender({ opened: pnu });
  };
  if (press) result.current.current = pnu;
  rerender({ opened: pnu });
  return { told, marked, client, rerender, build };
}
const land = (of: Parameters<typeof parcel>[1]) => () =>
  Response.json(parcel({}, { pnu: NOW, numbers: [{ pnu: BEFORE }, { pnu: NOW }], ...of }));
const at = { lat: 400, lon: 300 };
/** The one on the spot of one that ended. */
const TODAY = "9999900501107370002";
const ENDED = { place_id: placeOf(NOW), pnu: BEFORE };

it("comes to a parcel opened by the number it had before, in the part no panel covers, and marks it", async () => {
  const { told, marked } = open(BEFORE, land(at));
  // Marked at once by the number it was opened with, the map's own when that is known.
  expect(marked.at(-1)).toEqual([BEFORE]);
  await waitFor(() => expect(told).toEqual([["morph", [300 - 200 / 2 ** 10, 400], 18]]));
  expect(marked.at(-1)).toContain(NOW);
});

it("comes to one opened by a link, which is read before the map is there", async () => {
  const { told, client, build } = open(NOW, land(at), { built: false });
  await waitFor(() => expect(client.getQueryData(parcelQuery(NOW).queryKey)).toBeTruthy());
  expect(told).toEqual([]);
  build();
  await waitFor(() => expect(told).toHaveLength(1));
});

it("keeps the zoom of a map that is close already, and stays where the parcel is seen", async () => {
  const hidden = open(NOW, land(at), { zoom: 19 });
  await waitFor(() => expect(hidden.told).toEqual([["pan", [100, 400]]]));
  const seen = open(NOW, land({ lat: 400, lon: 700 }), { zoom: 19 });
  await waitFor(() => expect(seen.marked.at(-1)).toContain(BEFORE));
  expect(seen.told).toEqual([]);
});

it("only marks one pressed on the map, and comes to it when it is opened again from elsewhere", async () => {
  const { told, marked, rerender } = open(NOW, land(at), { press: true });
  await waitFor(() => expect(marked.at(-1)).toContain(BEFORE));
  expect(told).toEqual([]);
  rerender({ opened: undefined });
  expect(marked.at(-1)).toEqual([]);
  rerender({ opened: NOW });
  await waitFor(() => expect(told).toHaveLength(1));
});

it.each([
  ["by the number it has today", NOW, {}],
  ["as the land on its spot today, for one that ended", placeOf(TODAY), { instead_of: ENDED }],
])("stays where the visitor pressed when what was pressed opens %s", async (_, name, over) => {
  // The map draws the number it had before.
  const today = "instead_of" in over && { pnu: TODAY, numbers: [{ pnu: TODAY }] };
  const answer = land({ ...at, ...today, ...over });
  const { told, rerender, client } = open(BEFORE, answer, { press: true });
  await waitFor(() => expect(client.isFetching()).toBe(0));
  rerender({ opened: name });
  await waitFor(() => expect(client.isFetching()).toBe(0));
  expect(told).toEqual([]);
  // Another one, then the same from elsewhere: the map comes to it.
  rerender({ opened: undefined });
  rerender({ opened: name });
  await waitFor(() => expect(told).toHaveLength(1));
});

it.each([
  ["has no point", land({ lat: null, lon: null })],
  ["cannot be read", () => new Response(null, { status: 503 })],
])("leaves the map as it is when the parcel %s", async (_, answer) => {
  const { told, marked, client } = open(NOW, answer);
  await waitFor(() => expect(client.isFetching()).toBe(0));
  expect(told).toEqual([]);
  expect(marked.at(-1)).toContain(NOW);
});

it.each([
  ["moves once, to beside the panel that opened over the press", 300, [["pan", [100, 400]]]],
  ["stays when the press is seen beside the panel", 700, []],
])("%s", (_, lon, moves) => {
  const { map, told } = mapAt(16);
  const bring = (to: { lat: number; lon: number }) => void bringToSight(map, container, to);
  const { rerender } = renderHook(({ opened }) => usePressInSight(opened, bring), {
    initialProps: { opened: undefined as string | undefined },
  });
  useMapStore.setState({ pressed: { id: BEFORE, at: { lat: 400, lon } } });
  rerender({ opened: BEFORE });
  expect(told).toEqual(moves);
  // It turns out to be called otherwise, is closed, and is opened again from elsewhere.
  for (const opened of [NOW, undefined, BEFORE]) rerender({ opened });
  expect(told).toEqual(moves);
});

it("forgets a press on what was open already", () => {
  const { map, told } = mapAt(16);
  const bring = (to: { lat: number; lon: number }) => void bringToSight(map, container, to);
  const { rerender } = renderHook(({ opened }) => usePressInSight(opened, bring), {
    initialProps: { opened: NOW as string | undefined },
  });
  useMapStore.setState({ pressed: { id: NOW, at } });
  for (const opened of [undefined, NOW]) rerender({ opened });
  expect(told).toEqual([]);
});

const COMPLEX = { kind: "complex", id: "c1", view: "summary" } as const;
const PARCEL = { kind: "parcel", id: NOW, view: "summary" } as const;
const TOWN = { kind: "town", id: "99999005", view: "summary" } as const;

it.each([
  ["a complex", COMPLEX, 15],
  ["a 읍면동, asked for by its whole code", TOWN, 13],
])(
  "comes to %s opened by a link once there is a map, and stays when it was pressed",
  async (_, entry, zoom) => {
    const found = { found: [{ region: { full_name: "가상시 가상동", ...at } }] };
    vi.stubGlobal("fetch", async (url: string | URL) =>
      String(url).endsWith("regions:lookup?codes=9999900500")
        ? Response.json(found)
        : new Response(null, { status: 404 }),
    );
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    client.setQueryData(complexPointKey(COMPLEX.id), at);
    const { map, told } = mapAt(8);
    const bring = (to: { lat: number; lon: number }, closer: number) =>
      void bringToSight(map, container, to, closer);
    const wrapper = ({ children }: { children: ReactNode }) => (
      <QueryClientProvider client={client}>{children}</QueryClientProvider>
    );
    const { rerender } = renderHook(
      ({ first, built }: { first: PanelStackEntry | undefined; built: boolean }) => {
        useOpenedRegion(first, built ? {} : null, bring);
        usePressInSight(first?.id, () => {});
      },
      { wrapper, initialProps: { first: entry as PanelStackEntry | undefined, built: false } },
    );
    await waitFor(() => expect(client.isFetching()).toBe(0));
    expect(told).toEqual([]);
    rerender({ first: entry, built: true });
    expect(told).toEqual([["morph", expect.anything(), zoom]]);
    rerender({ first: undefined, built: true });
    useMapStore.setState({ pressed: { id: entry.id } });
    rerender({ first: entry, built: true });
    expect(told).toHaveLength(1);
  },
);

it("leaves the map at a parcel, whose 읍면동 its panel has read", () => {
  const client = new QueryClient();
  client.setQueryData(["region", NOW.slice(0, 10)], at);
  const bring = vi.fn();
  renderHook(() => useOpenedRegion(PARCEL, {}, bring), {
    wrapper: ({ children }: { children: ReactNode }) => (
      <QueryClientProvider client={client}>{children}</QueryClientProvider>
    ),
  });
  expect(bring).not.toHaveBeenCalled();
});
