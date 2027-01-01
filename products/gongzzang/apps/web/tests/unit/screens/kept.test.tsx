/** 관심: 담은 매물과 담은 산업단지, 휴대폰의 최근 본 매물, 그리고 뺀 것이 제자리에 남는지. */

import { Toasts } from "@perfectory/ui";
import { fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { KeptScreen } from "@/screens/kept/kept";
import { useMapStore } from "@/stores/map";
import { sawListing, useRecentListings } from "@/stores/recent";
import { answerPlatform, show, words } from "../../show";

const at = vi.hoisted(() => ({ search: "", narrow: false }));
vi.mock("next/navigation", () => ({
  useRouter: () => ({ push: vi.fn() }),
  useSearchParams: () => new URLSearchParams(at.search),
}));
vi.mock("@/screens/frame/map-board", () => ({
  MapBoard: ({ children }: { children: React.ReactNode }) => children,
}));
vi.mock("@/lib/session/signed-in", () => ({
  useSignedIn: () => true,
  isSignedIn: () => true,
}));
vi.mock("@/lib/panel/use-panel-stack", () => ({
  usePanelStack: () => ({ stack: { v: 1, entries: [] }, open: vi.fn() }),
}));
vi.mock("@/lib/api/complexes", async (original) => ({
  ...(await original<typeof import("@/lib/api/complexes")>()),
  complexIndexQuery: {
    queryKey: ["complex-index"],
    queryFn: async () => ({
      complexes: ["c1", "c2"].map((id) => ({
        complex_id: id,
        official_complex_code: id,
        name: `가상단지 ${id}`,
        kind: "national",
        official_area_sqm: "1000000",
      })),
    }),
  },
}));

const T = words.kept;
const H = words.find.heart;

/** 매물 `gone` 은 이제 볼 수 없어요. */
const listing = (id: string) => ({
  listing: {
    listing_id: id,
    category: "factory",
    deal_type: "sale",
    transaction_method: "direct",
    scope: "all",
    sale_price_krw: 1_200_000_000,
    parcels: [],
    spaces: [],
  },
  address: `가상도 가상시 ${id}동 12-3`,
  area: { land_m2: 1652.4, floor_m2: null, main: "land" },
  building: { built_year: null, floor: null, name: null },
  enclosing_complex_id: null,
  enclosing_complex_name: null,
  industries: [],
  zone_name: null,
  organization_id: null,
  point: [127.123, 36.123],
  unit_price: null,
});

let kept: Record<string, string[]>;
let refuse: boolean;

/** 담은 것을 적어 두는 회원 서비스: 새로 담은 것이 맨 앞이에요. */
function answerInterest(call: string): Response | undefined {
  const [, method, kind = "", id] =
    /^(\w+) \/me\/interests(?:\?target_kind=|\/)(\w+)\/?(.*)$/.exec(call) ?? [];
  if (!method) return undefined;
  const ids = kept[kind] ?? [];
  if (method === "GET") {
    const since = "2026-12-01T00:00:00Z";
    return Response.json(ids.map((target_id) => ({ target_kind: kind, target_id, since })));
  }
  if (refuse) return new Response(null, { status: 503 });
  kept[kind] = [...(method === "PUT" && id ? [id] : []), ...ids.filter((each) => each !== id)];
  return new Response(null, { status: 204 });
}

const answerCounts = (call: string) =>
  call.startsWith("GET /listings/complex-counts")
    ? Response.json([{ enclosing_complex_id: "c1", count: 12 }])
    : undefined;

function answerListing(call: string): Response | undefined {
  const id = /^GET \/listings\/(\w+)/.exec(call)?.[1];
  if (!id) return undefined;
  return id === "gone" ? new Response(null, { status: 404 }) : Response.json(listing(id));
}

let sent: ReturnType<typeof answerPlatform>;
beforeEach(() => {
  at.search = "";
  at.narrow = false;
  refuse = false;
  useRecentListings.setState({ listings: [] });
  vi.stubGlobal("matchMedia", () => ({
    matches: at.narrow,
    addEventListener: () => {},
    removeEventListener: () => {},
  }));
  sent = answerPlatform(
    (call) => answerInterest(call) ?? answerCounts(call) ?? answerListing(call),
  );
});
afterEach(() => vi.unstubAllGlobals());

const open = () =>
  show(
    <>
      <KeptScreen />
      <Toasts />
    </>,
  );
/** 카드들의 하트가 채워졌는지, 보이는 순서대로. */
const hearts = (label: string) =>
  screen.getAllByRole("button", { name: label }).map((it) => it.getAttribute("aria-pressed"));

describe.each([
  ["listing", "listing", H.listing],
  ["complex", "industrial_complex", H.complex],
] as const)("the kept %ss", (see, kind, heart) => {
  const ids = see === "listing" ? ["a", "b"] : ["c1", "c2"];
  beforeEach(() => {
    at.search = `see=${see}`;
    kept = { [kind]: [...ids] };
  });

  it("stay where they were when one is let go, and it is taken again there", async () => {
    open();
    await waitFor(() => expect(hearts(heart.keep)).toEqual(["true", "true"]));
    const second = () => screen.getAllByRole("button", { name: heart.keep })[1] as HTMLElement;
    fireEvent.click(second());
    await waitFor(() => expect(kept[kind]).toEqual([ids[0]]));
    expect(hearts(heart.keep)).toEqual(["true", "false"]);
    const count = (number: number) => T.count[see].replace("{count, number}", String(number));
    expect(await screen.findByText(count(1))).toBeInTheDocument();

    fireEvent.click(second());
    await waitFor(() => expect(kept[kind]).toHaveLength(2));
    // 서버는 새로 담은 것을 맨 앞에 두지만, 보던 줄은 움직이지 않아요.
    expect(kept[kind]?.[0]).toBe(ids[1]);
    expect(hearts(heart.keep)).toEqual(["true", "true"]);
    expect(await screen.findByText(count(2))).toBeInTheDocument();
  });

  it("offer to let go one that can no longer be seen", async () => {
    kept = { [kind]: [ids[0] as string, "gone"] };
    open();
    const row = await screen.findByRole("button", { name: new RegExp(T.gone[see]) });
    refuse = true;
    fireEvent.click(row);
    expect(await screen.findByText(heart.failed)).toBeInTheDocument();
    refuse = false;
    fireEvent.click(await screen.findByRole("button", { name: new RegExp(T.gone[see]) }));
    await waitFor(() => expect(screen.queryByText(T.gone[see])).toBeNull());
    expect(kept[kind]).toEqual([ids[0]]);
  });

  it("say when there are none", async () => {
    kept = {};
    open();
    expect(await screen.findByText(T.none[see])).toBeInTheDocument();
  });
});

it("shows on the map what is kept, only while it is looked at", async () => {
  kept = { listing: ["a"] };
  const { unmount } = open();
  await waitFor(() =>
    expect(useMapStore.getState().kept).toEqual({
      listings: [
        { id: "a", at: [127.123, 36.123], tag: expect.objectContaining({ deal_type: "sale" }) },
      ],
      complexes: [],
      settled: true,
    }),
  );
  unmount();
  expect(useMapStore.getState().kept).toBeNull();
});

it("says how many listings each kept complex has, and when it has none", async () => {
  kept = { industrial_complex: ["c1", "c2"] };
  at.search = "see=complex";
  open();
  expect(await screen.findByText("매물 12개")).toBeInTheDocument();
  expect(screen.getAllByText("지금 나온 매물이 없어요")).toHaveLength(1);
});

it("keeps what is looked at in the address", async () => {
  kept = {};
  open();
  fireEvent.click(screen.getByRole("radio", { name: T.tab.complex }));
  expect(new URL(window.location.href).searchParams.get("see")).toBe("complex");
});

describe("the listings seen lately", () => {
  beforeEach(() => {
    kept = {};
    at.search = "see=recent";
    for (const id of ["b", "gone", "a", "b"]) sawListing({ id, label: id, note: "" });
  });

  it("are a phone's, newest first and each once, without the ones that are gone", async () => {
    at.narrow = true;
    open();
    const cards = await screen.findAllByRole("button", { name: /가상도 가상시/ });
    await waitFor(() => expect(screen.queryByText(T.gone.listing)).toBeNull());
    expect(cards.map((it) => /(\w)동/.exec(it.getAttribute("aria-label") ?? "")?.[1])).toEqual([
      "b",
      "a",
    ]);
  });

  it("are in the side menu on a computer, so not here", async () => {
    open();
    expect(await screen.findByText(T.none.listing)).toBeInTheDocument();
    expect(screen.queryByText(T.tab.recent)).toBeNull();
    expect(sent("GET /listings/a")).toHaveLength(0);
  });
});
