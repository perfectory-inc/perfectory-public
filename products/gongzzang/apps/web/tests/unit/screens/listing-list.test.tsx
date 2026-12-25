import { formatPriceShort } from "@perfectory/korean";
import { Panel } from "@perfectory/ui";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, within } from "@testing-library/react";
import { NextIntlClientProvider } from "next-intl";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import find from "@/lib/i18n/messages/find.ko.json";
import listings from "@/lib/i18n/messages/listings.ko.json";
import { formatAreaRound } from "@/lib/listings/format";
import { fetchListingCount, fetchListingPage, type ListingView } from "@/lib/listings/platform";
import { dotsOf } from "@/lib/map/dots-of";
import { Filters } from "@/screens/find/filters";
import { shortTownOf } from "@/screens/find/listing-card";
import { useListingCards } from "@/screens/find/listing-list";
import { useMapStore } from "@/stores/map";

const params = vi.hoisted(() => new URLSearchParams());
vi.mock("next/navigation", () => ({
  useSearchParams: () => params,
  useRouter: () => ({ push: () => {} }),
}));
vi.mock("@/lib/listings/platform", async (original) => ({
  ...(await original<typeof import("@/lib/listings/platform")>()),
  fetchListingPage: vi.fn(),
  fetchListingCount: vi.fn(),
}));
vi.mock("@/lib/api/complexes", () => ({
  complexIndexQuery: {
    queryKey: ["complex-index"],
    queryFn: async () => ({ complexes: [{ complex_id: "id-900010", name: "가상단지" }] }),
  },
}));
vi.mock("@/screens/find/heart", () => ({ Heart: () => null }));

/** Every sentinel a list watches is in view at once, as it is at the foot of a list that did not grow. */
class InView {
  constructor(private readonly seen: IntersectionObserverCallback) {}
  observe() {
    this.seen(
      [{ isIntersecting: true } as IntersectionObserverEntry],
      this as unknown as IntersectionObserver,
    );
  }
  disconnect() {}
}

const page = (ids: string[], next_page_token: string | null) =>
  ({
    items: ids.map((listing_id) => ({
      listing: {
        listing_id,
        category: "factory",
        deal_type: "sale",
        transaction_method: "direct",
        scope: "whole",
        sale_price_krw: 1_200_000_000,
        parcels: [],
        spaces: [],
      },
      address: `가상도 가상시 ${listing_id} 737-1`,
      area: { land_m2: 1652.4, floor_m2: null, main: "land" },
      building: { built_year: 2016, name: null, floor: null },
      enclosing_complex_id: "id-900010",
      zone_name: "일반공업지역",
      organization_id: null,
      point: null,
      unit_price: { by: "land", krw_per_m2: 1_000_000 },
    })),
    next_page_token,
  }) as never;

function List() {
  return <Panel title="목록" cards={useListingCards().cards} />;
}
const show = (children = <List />) =>
  render(
    <NextIntlClientProvider locale="ko" messages={{ ...find, ...listings }}>
      <QueryClientProvider
        client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}
      >
        {children}
      </QueryClientProvider>
    </NextIntlClientProvider>,
  );

beforeEach(() => {
  vi.stubGlobal("IntersectionObserver", InView);
  useMapStore.setState({ box: "1,1,2,2" });
  vi.mocked(fetchListingCount).mockResolvedValue({ count: 4, more: false, locked_count: 0 });
});
afterEach(() => {
  vi.unstubAllGlobals();
  vi.mocked(fetchListingPage).mockReset();
  for (const name of [...params.keys()]) params.delete(name);
});

it("says what each is, its price, its area and its price by 3.3㎡, and where without the lot", async () => {
  vi.mocked(fetchListingPage).mockResolvedValue(page(["가동"], null));
  show();
  const card = (await screen.findByRole("button", { name: /^공장 매매 12억/ })).parentElement;
  const said = within(card as HTMLElement);
  expect(said.getByText("가상시 가동")).toBeTruthy();
  expect(await said.findByText("가상단지")).toBeTruthy();
  expect(said.getByText("토지 1,652㎡")).toBeTruthy();
  expect(said.getByText("2016년")).toBeTruthy();
  expect(said.getByText("땅 3.3㎡당 331만")).toBeTruthy();
  expect(said.getByText("직거래")).toBeTruthy();
  expect(await screen.findByText("매물 4개")).toBeTruthy();
});

it("writes on the map's tag the area and the price the card says, and stands it out while pointed at", async () => {
  const [one] = (page(["가동"], null) as { items: [ListingView] }).items;
  const at = { point: [127.123, 36.123] };
  const spaces = [{ unit_id: "u", building_id: "b" }];
  const views = [
    { ...one, ...at, area: { land_m2: 33.1, floor_m2: 264.4, main: "floor" } },
    { ...one, ...at, area: { land_m2: null, floor_m2: 512.6, main: "floor" } },
    { ...one, ...at, area: { land_m2: 3305.8, floor_m2: null, main: "land" } },
  ].map((view, i) => {
    const kind = [{ spaces }, { scope: "part", spaces }, { category: "land" }][i];
    const own = { listing_id: `${i}`, sale_price_krw: (i + 3) * 100_000_000 };
    return { ...view, listing: { ...one.listing, ...kind, ...own } } as unknown as ListingView;
  });
  vi.mocked(fetchListingPage).mockResolvedValue({ items: views, next_page_token: null });
  show();
  for (const { id, tag } of dotsOf(views)) {
    const price = formatPriceShort(tag.sale_price_krw ?? 0);
    const card = await screen.findByRole("button", { name: new RegExp(`매매 ${price},`) });
    expect(card.parentElement?.textContent).toContain(formatAreaRound(tag.area_m2 ?? 0, false));
    fireEvent.pointerEnter(card, { pointerType: "mouse" });
    expect(useMapStore.getState().pointed?.id).toBe(id);
    fireEvent.pointerLeave(card, { pointerType: "mouse" });
    expect(useMapStore.getState().pointed).toBeNull();
  }
  expect.assertions(9);
});

it("asks for the listings of a zone, and names one that only the address asks for by what it is", async () => {
  params.set("zone_code", "UQA320");
  const first = show(<Filters />);
  expect(await screen.findByRole("button", { name: "일반공업지역" })).toBeTruthy();
  first.unmount();
  params.set("zone_code", "UQA122");
  show(<Filters />);
  expect(await screen.findByRole("button", { name: "용도지역" })).toBeTruthy();
});

it("says how many are hidden after three, and how to see them when asked", async () => {
  vi.mocked(fetchListingCount).mockResolvedValue({ count: 4, more: false, locked_count: 7 });
  vi.mocked(fetchListingPage).mockResolvedValue(page(["가동", "나동", "다동", "라동"], null));
  show();
  const locked = await screen.findByRole("button", { name: "이 근처에 숨겨진 매물 7개" });
  const names = screen.getAllByRole("button").map((one) => one.getAttribute("aria-label") ?? "");
  const cards = names.filter((name) => /매매|숨겨진/.test(name));
  expect(cards.findIndex((name) => name.includes("숨겨진"))).toBe(3);
  expect(screen.queryByRole("button", { name: "사업자 인증하기" })).toBeNull();
  fireEvent.click(locked);
  expect(screen.getByRole("button", { name: "사업자 인증하기" })).toBeTruthy();
});

it("keeps what it read when the next page does not come, asks no more by itself, and again when pressed", async () => {
  vi.mocked(fetchListingPage)
    .mockResolvedValueOnce(page(["가동"], "second"))
    .mockRejectedValueOnce(new Error("503"))
    .mockResolvedValueOnce(page(["나동"], null));
  show();
  fireEvent.click(await screen.findByRole("button", { name: "다시 불러오기" }));
  expect(await screen.findByText("가상시 나동")).toBeTruthy();
  expect(screen.getByText("가상시 가동")).toBeTruthy();
  expect(fetchListingPage).toHaveBeenCalledTimes(3);
  expect(screen.queryByRole("button", { name: "다시 불러오기" })).toBeNull();
});

it("offers to drop the conditions only when there are some", async () => {
  vi.mocked(fetchListingPage).mockResolvedValue(page([], null));
  const first = show();
  expect(await screen.findByText("여기에는 맞는 매물이 없어요")).toBeTruthy();
  expect(screen.queryByRole("button", { name: "조건 지우기" })).toBeNull();
  first.unmount();
  params.set("category", "land");
  show();
  expect(await screen.findByRole("button", { name: "조건 지우기" })).toBeTruthy();
});

it("waits for the map to say where it looks, and lists everywhere when there is no map", async () => {
  vi.mocked(fetchListingPage).mockResolvedValue(page(["가동"], null));
  useMapStore.setState({ box: undefined });
  show();
  expect(fetchListingPage).not.toHaveBeenCalled();
  useMapStore.setState({ box: null });
  expect(await screen.findByText("가상시 가동")).toBeTruthy();
  expect(vi.mocked(fetchListingPage).mock.calls[0]?.[0]).toEqual({ filters: {} });
});

it("leaves the province out of a card, unless no city follows it", () => {
  expect(shortTownOf("가상도 가상시 나구 다동 12-3")).toBe("가상시 나구 다동");
  expect(shortTownOf("가상특별자치시 다동 산 12")).toBe("가상특별자치시 다동");
});
