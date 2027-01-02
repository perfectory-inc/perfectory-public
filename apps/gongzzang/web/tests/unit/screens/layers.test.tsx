import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { beforeEach, expect, it, vi } from "vitest";
import { useListingMap } from "@/lib/map/use-listing-map";
import type { DealRegions } from "@/lib/search/data-api";
import { FarOnly } from "@/screens/find/deal-layer";
import { Layers, LayersOn } from "@/screens/find/layers";
import ListingMap from "@/screens/find/listing-map";
import { MapTools } from "@/screens/find/map-tools";
import TownPanel from "@/screens/find/town-panel";
import { useMapStore } from "@/stores/map";
import { press, show } from "@/tests/show";

vi.hoisted(() => {
  process.env.NEXT_PUBLIC_DATA_API_ORIGIN ??= "https://api.example.test";
});
vi.mock("next/navigation", () => ({ usePathname: () => "/listings" }));
vi.mock("@/lib/listings/use-find", () => ({ useFind: () => ({}) }));
vi.mock("@/lib/map/use-listing-map", () => ({ useListingMap: vi.fn() }));
vi.mock("@/lib/panel/use-panel-stack", () => ({
  usePanelStack: () => ({ stack: { v: 1, entries: [] }, pop: vi.fn(), open: vi.fn() }),
}));

const TOWN = "99999005";
const NONE = { basis: "land" as const, deal_count: 0 };
const PRICE = { basis: "land" as const, deal_count: 19, median_10k_krw_per_m2: 100 };
const regions = (kind: DealRegions["kind"], placed: number): DealRegions => ({
  kind,
  level: "legal_dong",
  from: "2098-03-01",
  to: "2099-02-28",
  regions: [
    {
      code: TOWN,
      name: "가상동",
      deal_count: 31,
      placed_deal_count: placed,
      whole_price: PRICE,
      whole_price_by_building: { basis: "building", deal_count: 17, median_10k_krw_per_m2: 200 },
      unit_price: { ...NONE, basis: "building" },
    },
  ],
});
const first = useMapStore.getState();
let marked = 24;
let years: unknown[] = [];
beforeEach(() => {
  useMapStore.setState({ ...first, dealsOffered: true }, true);
  [marked, years] = [24, []];
  vi.stubGlobal("fetch", async (address: URL | string) => {
    const { pathname, searchParams } = new URL(String(address));
    if (pathname.endsWith("/regions"))
      return Response.json(regions(searchParams.get("kind") as DealRegions["kind"], marked));
    if (pathname.includes("/cells/"))
      return Response.json({
        parcels: { pnu: [], lat: [], lon: [], deal_count: [] },
        deals: {
          kind: [],
          sold: [],
          deal_date: [],
          amount_10k_krw: [],
          price_10k_krw_per_m2: [],
          price_basis: [],
          estimated: [],
        },
        left_out_deal_count: 0,
      });
    return Response.json({
      kind: searchParams.get("kind"),
      as_of: "2099-03-09",
      regions: [{ legal_dong_code: `${TOWN}00`, name: "가상동" }],
      years,
      deals: [],
    });
  });
});
const both = (
  <>
    <Layers zoned />
    <LayersOn />
  </>
);
const deals = () => useMapStore.getState().layers.deals;

it("starts with nothing on, and turns the deals on with those of factories alone", () => {
  show(both);
  expect(screen.queryByRole("group", { name: "지도에 겹쳐 본 것" })).toBeNull();
  press("레이어 고르기, 지도에 겹쳐 보기");
  expect(screen.queryByText("실거래 종류")).toBeNull();
  fireEvent.click(screen.getByRole("switch", { name: /실거래 값/ }));
  expect(deals().kinds).toEqual(["factory"]);
  fireEvent.click(screen.getByRole("switch", { name: /실거래 값/ }));
  expect(deals().kinds).toEqual([]);
});

it("offers no deals until they are seen on real phones", () => {
  useMapStore.setState({ dealsOffered: false });
  show(both);
  press("레이어 고르기, 지도에 겹쳐 보기");
  expect(screen.queryByRole("switch", { name: /실거래 값/ })).toBeNull();
  expect(screen.getByRole("checkbox", { name: "용도지역" })).toBeVisible();
});

it("says what is on the map, and takes it off when pressed", () => {
  useMapStore.setState({
    layers: {
      deals: { kinds: ["factory", "land"], per: "area", since: "3" },
      zones: [],
    },
  });
  show(both);
  press("실거래 2종류 3.3㎡당 3년 끄기");
  expect(deals()).toEqual({ kinds: [], per: "area", since: "3" });
});

it("says why a map come near is empty of land deals, and goes back to where they are", async () => {
  marked = 0;
  const map = { getCenter: () => "here", morph: vi.fn() };
  const on = (kinds: readonly ("factory" | "land")[]) =>
    useMapStore.setState({
      layers: { deals: { kinds, per: "total", since: "all" }, zones: [] },
      dealsSeen: { level: "parcel", squares: ["13977/6426"] },
    });
  on(["land"]);
  show(<FarOnly map={map as unknown as naver.maps.Map} />);
  fireEvent.click(
    await screen.findByRole("button", { name: "토지 값은 동마다 있어요 · 멀리 보기" }),
  );
  expect(map.morph).toHaveBeenCalledWith("here", 13);
  // Another kind's own prices may stand there.
  on(["factory", "land"]);
  await waitFor(() => expect(screen.queryByRole("button")).toBeNull());
});

it("says the deals could not be read, and asks again", async () => {
  const asked = vi.fn(async () => new Response(null, { status: 503 }));
  vi.stubGlobal("fetch", asked);
  useMapStore.setState({
    layers: {
      deals: { kinds: ["factory"], per: "total", since: "all" },
      zones: [],
    },
    dealsSeen: { level: "legal_dong", squares: [] },
  });
  show(both);
  const again = await screen.findByRole("button", { name: "실거래를 불러오지 못했어요 · 다시" });
  const before = asked.mock.calls.length;
  fireEvent.click(again);
  await waitFor(() => expect(asked.mock.calls.length).toBeGreaterThan(before));
});

it("says how many of a 동's deals have no known parcel, starting from the kind on the map", async () => {
  useMapStore.setState({
    layers: {
      deals: { kinds: ["commercial"], per: "total", since: "all" },
      zones: [],
    },
  });
  show(<TownPanel id={TOWN} />);
  expect(await screen.findByText("최근 1년 거래 31건")).toBeVisible();
  expect(screen.getByRole("radio", { name: "상가·업무" })).toHaveAttribute("aria-checked", "true");
  expect(screen.getByText("지도에 찍은 거래 24건")).toBeVisible();
  expect(screen.getByText("위치를 모르는 거래 7건")).toBeVisible();
  expect(screen.getByText("331만원")).toBeVisible();
  expect(screen.getByText("건물 3.3㎡당 661만원 (17건)")).toBeVisible();
  expect(
    screen.getByText("거래 19건으로 냈어요. 호실과 지분 거래, 넓이를 모르는 거래는 뺐어요."),
  ).toBeVisible();
  expect(await screen.findByRole("heading", { name: "가상동 실거래" })).toBeVisible();
});

it("sets one price large, and says a year's only when it is picked on the chart", async () => {
  years = [2097, 2098, 2099].map((year) => ({
    year,
    deal_count: 9,
    whole_price: { ...PRICE, median_10k_krw_per_m2: year === 2099 ? 90 : 110 },
    whole_price_by_building: { basis: "building", deal_count: 9, median_10k_krw_per_m2: 200 },
    unit_price: { ...NONE, basis: "building" },
  }));
  useMapStore.setState({
    layers: { deals: { kinds: ["factory"], per: "total", since: "all" }, zones: [] },
  });
  show(<TownPanel id={TOWN} />);
  expect(await screen.findByText("땅 3.3㎡당 · 해마다 가운데 값")).toBeVisible();
  expect(await screen.findByText("331만원")).toBeVisible();
  expect(screen.getByText("2097년보다 18% 내렸어요")).toBeVisible();
  expect(screen.queryByText(/298만원/)).toBeNull();
  fireEvent.change(screen.getByRole("slider"), { target: { value: "1" } });
  expect(screen.getByText("땅 3.3㎡당 · 2098년 동의 가운데 값")).toBeVisible();
  expect(screen.getByText("364만원 · 건물 3.3㎡당 661만원 (9건) · 거래 19건")).toBeVisible();
});

it("opens on the zoning of the price on the map, though another sold more in three years", async () => {
  const land = (zone?: string) => ({ zone, deal_count: 19, whole_price: PRICE, unit_price: NONE });
  vi.stubGlobal("fetch", async (address: URL | string) => {
    const { pathname, searchParams } = new URL(String(address));
    if (!pathname.endsWith("/regions"))
      return Response.json({
        kind: "land",
        zone: searchParams.get("zone") ?? "green",
        zones: {
          from: "2096-03-01",
          to: "2099-02-28",
          groups: [land("green"), { ...land("industrial"), deal_count: 5 }],
        },
        regions: [{ legal_dong_code: `${TOWN}00`, name: "가상동" }],
        years: [],
        deals: [],
      });
    const answer = regions("land", 24);
    return Response.json({
      ...answer,
      regions: answer.regions.map((one) => ({ ...one, zone: "industrial" })),
    });
  });
  useMapStore.setState({
    layers: { deals: { kinds: ["land"], per: "total", since: "all" }, zones: [] },
  });
  show(<TownPanel id={TOWN} />);
  expect(await screen.findByText("공업지역 땅 3.3㎡당 · 최근 1년 가운데 값")).toBeVisible();
  expect(screen.getByText(/다른 용도지역과 지분 거래/)).toBeVisible();
});

it("keeps the map and its other layers when one cannot be drawn", async () => {
  // A map whose engine is no longer the one our layers know.
  const mapbox = { getLayer: () => undefined };
  vi.mocked(useListingMap).mockReturnValue({
    container: { current: null },
    drawn: { map: {} as naver.maps.Map, mapbox },
    failed: null,
  });
  vi.spyOn(console, "error").mockImplementation(() => undefined);
  useMapStore.setState({
    layers: { ...first.layers, deals: { kinds: ["factory"], per: "total", since: "all" } },
  });
  show(
    <ListingMap mapKey="key">
      <p>매물</p>
    </ListingMap>,
  );
  const said = { name: "지도에 그리지 못했어요 · 다시 불러오기" };
  // The layer's own program is read first.
  expect(await screen.findByRole("button", said, { timeout: 15_000 })).toBeVisible();
  expect(screen.getByText("매물")).toBeVisible();
  expect(screen.getByRole("button", { name: "실거래 공장·창고 끄기" })).toBeVisible();
}, 20_000);

it("fetches the zones' tiles only while a zone is on", () => {
  const seen: Record<string, unknown> = {};
  const mapbox = {
    getLayer: (id: string) => (id.startsWith("zoning-") ? {} : undefined),
    setLayoutProperty: (id: string, _: string, value: unknown) => {
      seen[id] = value;
    },
  };
  show(<MapTools map={{} as naver.maps.Map} mapbox={mapbox} />);
  expect(seen).toEqual({ "zoning-fill": "none", "zoning-outline": "none" });
  const { layers } = useMapStore.getState();
  act(() => useMapStore.setState({ layers: { ...layers, zones: ["factoryLocation"] } }));
  expect(seen).toEqual({ "zoning-fill": "visible", "zoning-outline": "visible" });
});
