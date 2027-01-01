/** The door every parcel opens by (`screens/find/opened.tsx`), with the real address and the real panels behind it. */

import { act, fireEvent, screen } from "@testing-library/react";
import { useMemo, useSyncExternalStore } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { jibunOf } from "@/lib/parcels/address";
import { OpenBoard } from "@/screens/find/open-board";
import { Search } from "@/screens/frame/search";
import { parcel } from "@/tests/parcels";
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
const LOST = "9999900000100550000";
const LANDS = [
  { place_id: STANDING, codes: [BEFORE, NOW], area: 330.5 },
  { place_id: TODAY, codes: ["9999900000100440002"], area: 442, instead_of: [ENDED, GONE] },
  { place_id: "3a1b2c3d-4e5f-5a6b-8c7d-9e0f1a2b3c4d", codes: [LOST], area: 550, ended: true },
];
const FACTORY = {
  register_pk: "99999-1",
  purpose_name: "가상공장",
  floor_area_m2: 1200,
  built_year: 2001,
  unit_count: 0,
};
const LISTING = "00000000-0000-7000-8000-000000000001";
const T = words.find.parcel;

const asked: string[] = [];

function answer(path: string): Response {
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
  const [, name = "", units] = /^\/v1\/parcels\/([^/?]+)(\/units)?$/.exec(path) ?? [];
  if (units) return Response.json({ state: "none" });
  const land = LANDS.find(({ place_id, codes, instead_of = [] }) =>
    [place_id, ...codes, ...instead_of].includes(name),
  );
  if (!land) return new Response(null, { status: 404 });
  const { place_id, codes, area, ended, instead_of: [was, its] = [] } = land;
  const pnu = codes.at(-1) ?? "";
  return Response.json(
    parcel(
      {
        land_register: { area_m2: area },
        buildings: { buildings: [FACTORY], unlinked_unit_count: 0 },
      },
      {
        place_id,
        pnu,
        status: ended ? "ended" : "standing",
        numbers: codes.map((code) => ({ pnu: code })),
        address: { lot: jibunOf(pnu, "산") },
        ...(was && its && [was, its].includes(name) && { instead_of: { place_id: was, pnu: its } }),
      },
    ),
  );
}

beforeEach(() => {
  asked.length = 0;
  vi.stubGlobal("fetch", async (input: RequestInfo | URL) => {
    const { pathname, search } = new URL(String(input instanceof Request ? input.url : input));
    asked.push(pathname + search);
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
const landsAsked = () => asked.filter((path) => /^\/v1\/parcels\/[^/]+$/.test(path));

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
    expect(landsAsked()).toHaveLength(1);
  });

  it("opens one found by its place", async () => {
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

  it("opens the one a listing stands on by its place", async () => {
    open(`listing:${LISTING}.summary`);
    await screen.findByRole("heading", { name: "매매 1억" });
    press(words.find.listing.openParcel);
    expect(await land("12-3")).toBeVisible();
    expect(address()).toBe(`listing:${LISTING}.summary>parcel:${STANDING}.summary`);
  });

  it("opens a building of a parcel called by its place", async () => {
    open(`building:${STANDING}-${FACTORY.register_pk}.summary`);
    expect(await screen.findByRole("heading", { name: "가상공장" })).toBeVisible();
  });

  it("tells a parcel that could not be read from one that is none, and reads it again", async () => {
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

describe("a panel whose parcel cannot be read", () => {
  it.each([
    [T.title, `parcel:${STANDING}.summary`],
    [words.find.trades.title, `parcel:${STANDING}.trades`],
    [words.find.building.title, `building:${STANDING}-${FACTORY.register_pk}.summary`],
    [words.find.building.looseTitle, `building:${STANDING}-loose.summary`],
    [words.find.sale.way.court, `sale:${STANDING}-court-2026타경1-1.summary`],
    [words.find.sale.way.onbid, `sale:${STANDING}-onbid-1.summary`],
  ])("is called %s all the same", async (title, panel) => {
    vi.stubGlobal("fetch", async () => new Response(null, { status: 503 }));
    open(panel);
    const again = await screen.findByRole("button", { name: words.frame.waiting.reload });
    expect(screen.getByRole("region", { name: title })).toContainElement(again);
  });
});

describe("a parcel that ended", () => {
  it.each([
    ["the number it had", GONE],
    ["its place", ENDED],
  ])("gives way to the land there today, address and all, opened by %s", async (_, name) => {
    const seen = watch();
    open(`parcel:${name}.summary`);
    expect(await land("44-2")).toBeVisible();
    await expect.poll(address).toBe(`parcel:${TODAY}.summary`);
    expect(screen.getByText(T.number.replace("{number}", "9999900000100440002"))).toBeVisible();
    // Under its own address it is not asked for again.
    expect(landsAsked()).toEqual([`/v1/parcels/${name}`]);
    expect(seen).toEqual([`${TODAY} under parcel:${TODAY}.summary`]);
  });

  it("says there is nothing of it where no land stands today", async () => {
    open(`parcel:${LOST}.summary`);
    expect(await screen.findByText(T.none)).toBeVisible();
    expect(address()).toBe(`parcel:${LOST}.summary`);
  });
});
