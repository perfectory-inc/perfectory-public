/** The door every parcel opens by (`screens/find/opened.tsx`), with the real address and the real panels behind it. */

import { act, fireEvent, screen } from "@testing-library/react";
import { useMemo, useSyncExternalStore } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { OpenBoard } from "@/screens/find/open-board";
import { Search } from "@/screens/frame/search";
import { press, show, words } from "@/tests/show";
// The panels' code, loaded before the clock of the first test runs.
import "@/features/parcel/fact-words";
import "@/screens/find/building-panel";
import "@/screens/find/listing-panel";
import "@/screens/find/parcel-panel";

/** What Next does in the app: whoever reads the address hears of a change made through the history. */
const listeners = new Set<() => void>();
const heard = (listener: () => void) => {
  listeners.add(listener);
  return () => listeners.delete(listener);
};
vi.mock("next/navigation", () => ({
  usePathname: () => "/listings",
  useRouter: () => ({ push: vi.fn() }),
  useSearchParams: () => {
    const search = useSyncExternalStore(heard, () => window.location.search);
    return useMemo(() => new URLSearchParams(search), [search]);
  },
}));
const written = { push: window.history.pushState, replace: window.history.replaceState };

const BEFORE = "9999900001100120003";
const NOW = "9999900000100120003";
const STANDING = "0a1b2c3d-4e5f-5a6b-8c7d-9e0f1a2b3c4d";
/** A parcel that was split, and the one that stands on its spot today. */
const GONE = "9999900000100440000";
const ENDED = "1a1b2c3d-4e5f-5a6b-8c7d-9e0f1a2b3c4d";
const TODAY = "2a1b2c3d-4e5f-5a6b-8c7d-9e0f1a2b3c4d";
/** Nothing stands where this one ended. */
const LOST = "3a1b2c3d-4e5f-5a6b-8c7d-9e0f1a2b3c4d";
const LANDS = [
  { place_id: STANDING, codes: [BEFORE, NOW], now_at: STANDING, area: 330.5 },
  { place_id: ENDED, codes: [GONE], now_at: TODAY, area: 440 },
  { place_id: TODAY, codes: ["9999900000100440002"], now_at: TODAY, area: 442 },
  { place_id: LOST, codes: ["9999900000100550000"], now_at: null, area: 550 },
];
const BUILDING = "00000000-0000-8000-8000-000000000003";
const FACTORY = {
  id: BUILDING,
  parcel_id: "00000000-0000-8000-8000-000000000009",
  register_pk: "99999-1",
  purpose_code: "17000",
  structure_code: null,
  purpose_name: "가상공장",
  floor_area_m2: 1200,
  stories: 2,
  below_ground_floors: 0,
  has_rooftop: false,
  rooftop_usage: [],
  built_year: 2001,
  floors: [],
  units: [],
};
const LISTING = "00000000-0000-7000-8000-000000000001";
const T = words.find.parcel;

const asked: string[] = [];
/** Whether an ended parcel's documents are still served: by the edge they are not, a phone may hold them. */
let kept = true;
/** What a read waits for before it is answered. */
let until: (path: string) => Promise<void> | undefined;

function answer(path: string): Response {
  const place = /^\/v1\/places(?::lookup\?pnu=|\/)([^/?]+)$/.exec(path)?.[1];
  if (place) {
    const land = LANDS.find(({ place_id, codes }) => [place_id, ...codes].includes(place));
    if (!land) return new Response(null, { status: 404 });
    const { codes, area: _, ...at } = land;
    const current_code = at.now_at === at.place_id ? codes.at(-1) : null;
    return Response.json({ ...at, current_code, history: codes.map((code) => ({ code })) });
  }
  if (path === `/v1/listings/${LISTING}`) {
    return Response.json({
      listing: {
        listing_id: LISTING,
        category: "land",
        deal_type: "sale",
        transaction_method: "direct",
        sale_price_krw: 100_000_000,
        visibility: "public",
        updated_at: "2026-12-24T00:00:00Z",
        scope: "all",
        // Written when the parcel had its earlier number.
        parcels: [{ pnu: BEFORE, place_id: STANDING }],
        spaces: [],
      },
      address: "다다동 12-3",
      area: { floor_m2: null, land_m2: 330.5, main: "land" },
      point: null,
      unit_price: null,
      industries: [],
      organization_id: null,
    });
  }
  if (path.startsWith("/v1/search?")) {
    const hit = { pnu: NOW, place_id: STANDING, label: "다다동 12-3", matched: "exact" };
    return Response.json({ query: "", groups: [], lots: [hit], ended_lots: [] });
  }
  const [, edge, pnu] = /^\/v1\/(parcels|buildings)\/by-pnu\/(\d{19})(\?|$)/.exec(path) ?? [];
  const land = LANDS.find(({ codes }) => pnu && codes.includes(pnu));
  if (!land || (land.now_at !== land.place_id && !kept)) return new Response(null, { status: 404 });
  if (edge === "parcels") {
    return Response.json({ schema_version: "1", pnu, characteristics: { area_m2: land.area } });
  }
  return Response.json({
    schema_version: "foundation-platform.building_by_pnu_profile.v7",
    pnu,
    source: { table: "gold.building_panel", iceberg_snapshot_id: "1" },
    buildings: [FACTORY],
    unlinked_units: [],
  });
}

beforeEach(() => {
  asked.length = 0;
  kept = true;
  until = () => undefined;
  vi.stubGlobal("fetch", async (input: RequestInfo | URL) => {
    const { pathname, search } = new URL(String(input instanceof Request ? input.url : input));
    asked.push(pathname + search);
    await until(pathname + search);
    return answer(pathname + search);
  });
  for (const [how, go] of [
    ["pushState", written.push],
    ["replaceState", written.replace],
  ] as const) {
    vi.spyOn(window.history, how).mockImplementation((...to) => {
      go.apply(window.history, to);
      for (const tell of [...listeners]) tell();
    });
  }
});
afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

const address = () => new URLSearchParams(window.location.search).get("p");
const open = (panel: string) => {
  window.history.replaceState(null, "", `/listings?p=${panel}`);
  return show(<OpenBoard />);
};
const land = (lot: string) => screen.findByRole("heading", { name: lot });
const placesAsked = () => asked.filter((path) => /^\/v1\/places(:|\/[^/]+$)/.test(path));

/** Every land the screen showed with the address it stood under, one entry a change; and whatever it said of none. */
function watch(): string[] {
  const seen: string[] = [];
  const look = () => {
    const text = document.body.textContent ?? "";
    const lands = LANDS.flatMap(({ area, place_id }) =>
      text.includes(`${area}㎡`) ? [place_id] : [],
    );
    const said = text.includes(T.none) ? "none" : lands.join("+");
    const now = said && `${said} under ${address()}`;
    if (now && seen.at(-1) !== now) seen.push(now);
  };
  new MutationObserver(look).observe(document.body, {
    subtree: true,
    childList: true,
    characterData: true,
  });
  return seen;
}

describe("the door of a parcel", () => {
  it.each([
    ["the number it had before", BEFORE],
    ["the number it has", NOW],
    ["its place", STANDING],
  ])("opens the same land by %s, and leaves the address as it was given", async (_, name) => {
    open(`parcel:${name}.summary`);
    expect(await land("12-3")).toBeVisible();
    // The number shown is today's, by whichever name it was opened.
    const said = T.number.replace("{number}", NOW);
    expect(await screen.findByRole("button", { name: said })).toBeVisible();
    expect(address()).toBe(`parcel:${name}.summary`);
    expect(placesAsked()).toHaveLength(1);
  });

  describe("does not wait for the place to ask for the documents", () => {
    beforeEach(() => {
      until = (path) => (path.startsWith("/v1/places") ? new Promise(() => {}) : undefined);
    });

    it("of one pressed on the map or linked by a number", async () => {
      open(`parcel:${BEFORE}.summary`);
      expect(await land("12-3")).toBeVisible();
    });

    it("of one found, which opens by its place", async () => {
      window.history.replaceState(null, "", "/listings");
      show(
        <>
          <Search />
          <OpenBoard />
        </>,
      );
      const box = screen.getByRole("combobox");
      act(() => box.focus());
      fireEvent.change(box, { target: { value: "다다동 12-3" } });
      fireEvent.click(await screen.findByRole("option", { name: "다다동 12-3" }));
      expect(await land("12-3")).toBeVisible();
      expect(address()).toBe(`parcel:${STANDING}.summary`);
    });

    it("of the one a listing stands on, which opens by its place", async () => {
      open(`listing:${LISTING}.summary`);
      await screen.findByRole("heading", { name: "매매 1억" });
      press(words.find.listing.openParcel);
      expect(await land("12-3")).toBeVisible();
      expect(address()).toBe(`listing:${LISTING}.summary>parcel:${STANDING}.summary`);
    });
  });

  it("opens a building of a parcel called by its place", async () => {
    open(`building:${STANDING}-${BUILDING}.summary`);
    expect(await screen.findByRole("heading", { name: "가상공장" })).toBeVisible();
  });

  it("tells a place that could not be read from one that is none, and reads it again", async () => {
    let down = true;
    const up = answer;
    vi.stubGlobal("fetch", async (input: string | URL) => {
      const { pathname, search } = new URL(String(input));
      return down ? new Response(null, { status: 503 }) : up(pathname + search);
    });
    const { unmount } = open(`parcel:${STANDING}.summary`);
    const again = await screen.findByRole("button", { name: words.frame.waiting.reload });
    expect(screen.queryByText(T.none)).toBeNull();
    down = false;
    fireEvent.click(again);
    expect(await land("12-3")).toBeVisible();
    unmount();
    open("parcel:4a1b2c3d-4e5f-5a6b-8c7d-9e0f1a2b3c4d.summary");
    expect(await screen.findByText(T.none)).toBeVisible();
  });
});

describe("a parcel that ended", () => {
  const today = `${TODAY} under parcel:${TODAY}.summary`;

  it("gives way at once to the land there today, address and all, when its own came first", async () => {
    let tell = () => {};
    const told = new Promise<void>((answered) => {
      tell = answered;
    });
    until = (path) => (path.startsWith("/v1/places:lookup") ? told : undefined);
    const seen = watch();
    open(`parcel:${GONE}.summary`);
    expect(await land("44")).toBeVisible();
    tell();
    await expect.poll(address).toBe(`parcel:${TODAY}.summary`);
    expect(screen.queryByRole("heading", { name: "44" })).toBeNull();
    expect(await land("44-2")).toBeVisible();
    // Never the two together, nor one under the other's address.
    expect(seen).toEqual([`${ENDED} under parcel:${GONE}.summary`, today]);
  });

  it.each([
    ["the number it had", GONE],
    ["its place", ENDED],
  ])("is never shown when its place is known first, opened by %s", async (_, name) => {
    let come = () => {};
    const late = new Promise<void>((answered) => {
      come = answered;
    });
    until = (path) => (path.endsWith(GONE) && !path.startsWith("/v1/places") ? late : undefined);
    const seen = watch();
    open(`parcel:${name}.summary`);
    expect(await land("44-2")).toBeVisible();
    come();
    await act(() => new Promise((late) => setTimeout(late, 20)));
    expect(seen).toEqual([today]);
  });

  it("does not say there is nothing of the land while its place is on its way", async () => {
    kept = false;
    until = (path) =>
      path.startsWith("/v1/places:lookup")
        ? new Promise((late) => setTimeout(late, 80))
        : undefined;
    const seen = watch();
    open(`parcel:${GONE}.summary`);
    expect(await land("44-2")).toBeVisible();
    expect(seen).toEqual([today]);
  });

  it("says there is nothing of it where no land stands today", async () => {
    kept = false;
    open("parcel:9999900000100550000.summary");
    expect(await screen.findByText(T.none)).toBeVisible();
    expect(address()).toBe("parcel:9999900000100550000.summary");
  });
});
