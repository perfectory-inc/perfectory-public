import { dehydrate, HydrationBoundary, QueryClient } from "@tanstack/react-query";
import { cleanup, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { FactWords } from "@/features/parcel/fact-words";
import { listingPanelKey } from "@/lib/listings/platform";
import { QueryProvider } from "@/lib/query";
import ListingPanel from "@/screens/find/listing-panel";
import { useRecentListings } from "@/stores/recent";
import { press, show } from "@/tests/show";

const opened = vi.hoisted(() => [] as unknown[]);
vi.mock("next/navigation", () => ({
  useRouter: () => ({ push: vi.fn() }),
  useSearchParams: () => new URLSearchParams(),
  usePathname: () => "/listings",
}));
vi.mock("@/lib/panel/use-panel-stack", () => ({
  usePanelStack: () => ({ stack: { v: 1, entries: [] }, push: (one: unknown) => opened.push(one) }),
}));

const ID = "00000000-0000-7000-8000-000000000001";
const PNU = "9999900101100120003";
const LOT = "9999900101100130000";
const lot = (pnu: string, area_m2: number | null, state = "live") => ({
  pnu,
  place_id: `p_${pnu.slice(11, 15)}`,
  role: "attached",
  state,
  area_m2,
});
const WHOLE = { lots: [lot(PNU, 330.5), lot(LOT, 1000)], land_area_m2: 1330.5 };

/** Opens a made-up factory on two parcels, with `changes`; what is not answered here is not found. */
function open(
  changes: object = {},
  {
    site = WHOLE,
    view = {},
    answers = {},
    carried,
  }: {
    site?: object;
    view?: object;
    answers?: Record<string, unknown>;
    /** What the page read before the browser did. */
    carried?: () => Promise<unknown>;
  } = {},
) {
  const asked: string[] = [];
  const listing = {
    listing_id: ID,
    category: "factory",
    deal_type: "sale",
    transaction_method: "direct",
    sale_price_krw: 100_000_000,
    visibility: "public",
    updated_at: "2026-12-24T00:00:00Z",
    scope: "all",
    parcels: [{ pnu: PNU }],
    spaces: [{ pnu: PNU }],
    ...changes,
  };
  const said: Record<string, unknown> = {
    [`/v1/listings/${ID}`]: {
      listing,
      address: "다다동 12-3",
      area: { floor_m2: 330, land_m2: null, main: "floor" },
      point: null,
      unit_price: null,
      organization_id: null,
      industries: [],
      ...view,
    },
    "/v1/places:lookup": { place_id: "p_0012" },
    "/building-sites": { pnu: PNU, place_id: "p_0012", area_m2: 330.5, sites: [site] },
    ...answers,
  };
  vi.stubGlobal("fetch", async (input: RequestInfo | URL) => {
    const url = String(input instanceof Request ? input.url : input);
    asked.push(url);
    const at = Object.keys(said).find((part) => new URL(url, "http://x").pathname.endsWith(part));
    if (at) return Response.json(said[at]);
    const pnu = /\/v1\/parcels\/by-pnu\/(\d+)$/.exec(url)?.[1];
    if (!pnu) return new Response(null, { status: 404 });
    return Response.json({
      schema_version: "1",
      pnu,
      characteristics: { area_m2: pnu.endsWith(LOT.slice(10)) ? 1000 : 330.5 },
    });
  });
  const page = new QueryClient();
  if (carried) void page.prefetchQuery({ queryKey: listingPanelKey(ID), queryFn: carried });
  const panel = (
    <HydrationBoundary state={dehydrate(page, { shouldDehydrateQuery: () => true })}>
      <ListingPanel id={ID} />
    </HydrationBoundary>
  );
  // What fails on the way is asked for again by the app's own rule, not by the tests'.
  const shown = show(
    <FactWords>{carried ? <QueryProvider>{panel}</QueryProvider> : panel}</FactWords>,
  );
  return { ...shown, asked };
}
const beside = (name: string) => screen.queryByText(name)?.nextElementSibling?.textContent;
const part = (name: string) =>
  screen.findByRole("heading", { name }).then((it) => within(it.closest("section") as HTMLElement));

afterEach(() => {
  opened.length = 0;
  vi.unstubAllGlobals();
});

it("is remembered short enough for the menu: its kind, town and lot, and its price or rent", async () => {
  const seen = async (changes: object, address: string | null) => {
    const { unmount } = open(changes, { view: { address } });
    await screen.findByRole("heading", { name: /^(매매|임대) / });
    unmount();
    const { label, note } = useRecentListings.getState().listings[0] ?? {};
    return [label, note];
  };
  expect(await seen({ sale_price_krw: 2_680_000_000 }, "가상도 가상시 다다동 12-3")).toEqual([
    "공장 다다동 12-3",
    "매매 26.8억",
  ]);
  const lease = { deal_type: "lease", deposit_krw: 50_000_000, monthly_rent_krw: 4_200_000 };
  expect(await seen(lease, "가상도 가상시 다다동 산 12")).toEqual([
    "공장 다다동 산 12",
    "임대 420만",
  ]);
  expect(await seen({}, null)).toEqual(["공장", "매매 1억"]);
});

it("names the tab while it is open", async () => {
  const { unmount } = open({}, { view: { address: "가상도 가상시 다다동 12-3" } });
  await vi.waitFor(() => expect(document.title).toBe("공장 매매 1억, 가상시 다다동 — 공짱"));
  unmount();
  expect(document.title).toBe("공짱 — 산업용 부동산 정보");
});

it("is given to others by its own address", async () => {
  const writeText = vi.fn(async () => {});
  vi.stubGlobal("navigator", { ...navigator, clipboard: { writeText } });
  open();
  await screen.findByRole("heading", { name: "매매 1억" });
  press("공유");
  expect(writeText).toHaveBeenCalledWith(`${location.origin}/listings/${ID}`);
});

it("asks for the listing itself only when the page could not read it", async () => {
  const reads = (asked: string[]) =>
    asked.filter((url) => url.endsWith(`/v1/listings/${ID}`)).length;
  const gone = open({}, { carried: async () => null });
  await screen.findByText("매물을 찾을 수 없어요");
  expect(reads(gone.asked)).toBe(0);
  gone.unmount();
  const failed = open({}, { carried: () => Promise.reject(new Error("no answer")) });
  await screen.findByRole("heading", { name: "매매 1억" }, { timeout: 3000 });
  expect(reads(failed.asked)).toBe(1);
});

describe("the land a listing says", () => {
  const together = "1,330.5㎡ (402평), 2필지 합계";
  const landOf = async (changes: object, site?: object) => {
    const { asked, unmount } = open(changes, site && { site });
    const name = await screen.findByText(/^(토지 면적|건물이 선 땅)$/);
    const land = [name.textContent, name.nextElementSibling?.textContent];
    const [offered, kept] = [beside("내놓는 것"), beside("빠지는 땅")];
    unmount();
    return { land, offered, kept, sites: asked.some((url) => url.includes("/building-sites")) };
  };

  it("is what its building stands on, each parcel once, and what of it is not offered", async () => {
    expect((await landOf({})).land).toEqual(["토지 면적", together]);
    // The other parcel named too is not counted twice, by whichever of its numbers.
    const other = { pnu: `9999900102${LOT.slice(10)}`, place_id: "p_0013" };
    expect((await landOf({ parcels: [{ pnu: PNU }, other] })).land[1]).toBe(together);
    // Where the land is not offered its area does not read as what is.
    for (const scope of ["building_only", "part"]) {
      expect((await landOf({ scope })).land).toEqual(["건물이 선 땅", together]);
    }
    const { land, kept } = await landOf({ excluded_place_ids: ["p_0013"] });
    expect(land[1]).toBe("330.5㎡ (100평)");
    // Which land it is, not only how many.
    expect(kept).toBe("13 · 1,000㎡ (303평)");
  });

  it("goes too, or was not said to", async () => {
    expect((await landOf({})).offered).toBe("땅 포함");
    expect((await landOf({ scope: undefined })).offered).toBe("땅 포함 여부 확인 필요");
  });

  it("is the named parcel alone when another is not known, and land asks nothing more", async () => {
    const site = {
      lots: [lot(PNU, 330.5), lot(LOT, null, "unknown")],
      land_area_m2: null,
      land_area_unknown_reason: "lot_unknown",
    };
    expect((await landOf({}, site)).land[1]).toBe("적힌 주소만 330.5㎡ (100평) · 외 1필지");
    expect(await landOf({ category: "land", spaces: [] })).toMatchObject({
      land: ["토지 면적", "330.5㎡ (100평)"],
      offered: "땅 1필지",
      sites: false,
    });
  });
});

const building = (total_area_m2: number) => ({
  register_pk: `합성-${total_area_m2}`,
  total_area_m2,
  units: [],
  floors: [],
});
it.each([
  [
    { buildings: [building(300), building(94.5)], unlinked_units: [] },
    /대장에 2동 · 394.5㎡ \(119평\)\. 매물에 드는지는/,
  ],
  [{ buildings: [], unlinked_units: [] }, /대장에도 건물이 없어요/],
  [undefined, /^올린 분이 적지 않았어요$/],
])(
  "says a factory names no building, beside what the register says: %j",
  async (register, said) => {
    const { fetchBuildings } = await import("@/lib/api/buildings");
    vi.mocked(fetchBuildings).mockImplementation(async () => {
      if (!register) throw new Error("not read");
      return register as never;
    });
    open({ spaces: [] });
    const deal = await part("거래 조건");
    await vi.waitFor(() =>
      expect(deal.getByText("건물").nextElementSibling?.textContent).toMatch(said),
    );
  },
);
vi.mock("@/lib/api/buildings", async (original) => ({
  ...(await original<typeof import("@/lib/api/buildings")>()),
  fetchBuildings: vi.fn(async () => ({ buildings: [], unlinked_units: [] })),
}));

it.each([
  ["2020-01-02", "바로 입주할 수 있어요"],
  ["2099-01-02", "2099.01.02부터"],
])("says %s to move in as %s", async (available_from, said) => {
  open({ move_in_type: "immediate", available_from });
  const deal = await part("거래 조건");
  expect(deal.getByText("입주").nextElementSibling?.textContent).toBe(said);
});

it("says its facilities once for units alike, and its description a line a paragraph", async () => {
  const unit = (unit_id: string) => ({
    pnu: PNU,
    unit_id,
    space_id: unit_id,
    facilities: { floor_height_m: 6 },
  });
  open({
    scope: "part",
    spaces: [unit("u1"), unit("u2")],
    description: {
      type: "doc",
      content: ["첫 줄", "둘째 줄"].map((text) => ({
        type: "paragraph",
        content: [{ type: "text", text }],
      })),
    },
  });
  const facility = await part("시설");
  expect(facility.getAllByText("층고 (m)")).toHaveLength(1);
  expect((await part("설명")).getByText(/첫 줄/).textContent).toBe("첫 줄\n둘째 줄");
});

it("says when what it offers was approved, and the parking as all of the land's", async () => {
  const { fetchBuildings } = await import("@/lib/api/buildings");
  const one = { ...building(300), id: "b1", register_pk: "99999-1", approved_at: "2001-03-04" };
  vi.mocked(fetchBuildings).mockImplementation(
    async () =>
      ({
        site: { parking_count: 31 },
        buildings: [one, { ...one, register_pk: "99999-2", approved_at: null, built_year: 1999 }],
        unlinked_units: [],
      }) as never,
  );
  const whole = { pnu: PNU, building_register_key: "99999-2" };
  const some = { pnu: PNU, building_register_key: "99999-1", area_m2: 50 };
  open({ scope: "part", spaces: [whole, some] });
  const facility = await part("시설");
  expect(await facility.findByText(/1999년 사용승인/)).toBeTruthy();
  expect(facility.getByText(/2001\.03\.04 사용승인/)).toBeTruthy();
  expect(beside("땅 전체 주차")).toBe("31대 (건축물대장)");
  cleanup();
  open({ category: "land", spaces: [] });
  await part("거래 조건");
  expect(beside("땅 전체 주차")).toBeUndefined();
});

it("says of a land the zoning its listing answers, as its card does", async () => {
  const zoned = (zone_code: string, zone_name: string) => ({ zone_code, zone_name });
  const answers = {
    [`/v1/parcels/by-pnu/${PNU}`]: {
      schema_version: "1",
      pnu: PNU,
      characteristics: { area_m2: 330.5, road_contact: "소로한면" },
      zonings: [zoned("UQA430", "자연녹지지역"), zoned("UQA320", "일반공업지역")],
    },
  };
  open({ category: "land", spaces: [] }, { view: { zone_name: "일반공업지역" }, answers });
  await screen.findAllByText("소로한면");
  const [top] = screen.getAllByText("용도지역");
  expect(top?.nextElementSibling?.textContent).toBe("일반공업지역");
});

it("calls an industry by its name, not its code", async () => {
  open(
    { spaces: [{ pnu: PNU, facilities: { industry_codes: ["011", "259"] } }] },
    {
      view: {
        industries: [
          { code: "011", name: "가나 재배업" },
          { code: "259", name: "다라 제조업" },
        ],
      },
    },
  );
  await part("시설");
  expect(beside("업종")).toBe("가나 재배업, 다라 제조업");
});

it("says a rentless lease is one, no toilet is none, and a building in violation", async () => {
  open({
    deal_type: "lease",
    sale_price_krw: undefined,
    deposit_krw: 200_000_000,
    monthly_rent_krw: 0,
    spaces: [
      {
        pnu: PNU,
        violation_on_register: true,
        facilities: { directions: ["south"], toilet_count: 0 },
      },
    ],
  });
  expect(await screen.findByRole("heading", { name: "전세 2억" })).toBeTruthy();
  expect(screen.getAllByText("위반건축물").length).toBeGreaterThan(0);
  await part("시설");
  expect(beside("주된 출입구 기준 방향")).toBe("남");
  expect(beside("화장실")).toBe("없음");
});

it("shows its photos at a size made of them, by the passes its answer has when not everyone sees it", async () => {
  const [first, second] = ["a", "b"].map(
    (one) => `media/listing-photo/sha256/${one.repeat(64)}.jpg`,
  );
  const passed = (one: string) => ({ key: `${one}`, pass: `4102444800.${"c".repeat(64)}` });
  const seen = async (visibility: string, view: object) => {
    const { container, unmount } = open({ visibility, photos: [first, second] }, { view });
    await screen.findByRole("heading", { name: /^매매 / });
    const shown = [...container.querySelectorAll("img")].map(
      (image) => new URL(image.src).pathname,
    );
    unmount();
    return shown;
  };
  const sized = "/media/sized/width=400,fit=scale-down,format=webp,metadata=none/";
  expect(await seen("public", {})).toEqual(expect.arrayContaining([`${sized}${first}`]));
  const photos = { items: [passed(`${first}`)], expires_at: "2099-01-01T00:00:00Z" };
  expect(await seen("private", { photos })).toEqual(
    expect.arrayContaining([`${sized}${photos.items[0]?.pass}/${first}`]),
  );
});

describe("a listing of an office", () => {
  const ORGANIZATION = "00000000-0000-7000-8000-0000000000aa";
  const brokered = { transaction_method: "brokerage" };
  const view = { organization_id: ORGANIZATION };

  it("names the office: all five of what the law asks, and what the register does not say", async () => {
    const notice = {
      name: "가나다중개",
      representative_name: "가가가",
      registration_number: "99999-2099-00001",
      address: null,
      phone: "000-0000-0000",
    };
    const answers = { [`/organizations/${ORGANIZATION}/notice`]: notice };
    open(brokered, { view, answers });
    const office = await part("중개사");
    expect(await office.findByText("가가가")).toBeVisible();
    for (const said of ["가나다중개", "99999-2099-00001", "000-0000-0000", "확인되지 않아요"]) {
      expect(office.getByText(said)).toBeVisible();
    }
    expect(screen.getByText("가나다중개에서 올렸어요")).toBeVisible();
  });

  it("does not stay silent when the office cannot be read", async () => {
    open(brokered, { view });
    expect(await screen.findByText("중개사무소 정보를 불러오지 못했어요")).toBeVisible();
  });

  it("says nothing of an office the listing does not name", async () => {
    open(brokered, { view: { organization_id: null } });
    await screen.findByRole("heading", { name: "매매 1억" });
    expect(screen.queryByRole("heading", { name: "중개사" })).toBeNull();
    expect(screen.queryByText("중개사무소 정보를 불러오지 못했어요")).toBeNull();
  });
});

it("says where it is as the listing says, and that this is still being read when it does not", async () => {
  const { unmount } = open();
  await screen.findByRole("heading", { name: "매매 1억" });
  expect(screen.getAllByText("다다동 12-3")).toHaveLength(2);
  unmount();
  open({}, { view: { address: null } });
  expect(await screen.findAllByText("주소를 확인하고 있어요")).toHaveLength(2);
});

it("opens the parcel it stands on by its place, by its number until it has one, and its report", async () => {
  const PLACE = "0a1b2c3d-4e5f-5a6b-8c7d-9e0f1a2b3c4d";
  const { unmount } = open({ parcels: [{ pnu: PNU, place_id: PLACE }] });
  await screen.findByRole("heading", { name: "매매 1억" });
  press("이 땅 자세히 보기");
  unmount();
  open();
  await screen.findByRole("heading", { name: "매매 1억" });
  press("이 땅 자세히 보기");
  press("신고하기");
  expect(opened).toEqual([
    { kind: "parcel", id: PLACE, view: "summary" },
    { kind: "parcel", id: PNU, view: "summary" },
    { kind: "report", id: ID, view: "summary" },
  ]);
});
