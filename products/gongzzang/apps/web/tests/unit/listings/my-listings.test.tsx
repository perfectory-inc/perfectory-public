import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render, screen } from "@testing-library/react";
import { NextIntlClientProvider } from "next-intl";
import { afterEach, expect, it, vi } from "vitest";
import { MyListings } from "@/components/listings/my-listings";
import koMessages from "@/lib/i18n/ko.json";
import listingMessages from "@/lib/i18n/messages/listings.ko.json";
import { fetchMyListings } from "@/lib/listings/mutations";

vi.mock("@/lib/listings/mutations", async (original) => ({
  ...(await original<typeof import("@/lib/listings/mutations")>()),
  fetchMyListings: vi.fn(),
}));

/** What stands so, nothing else said of it. */
const row = (listing: object, publication = "unpublished", revision = "draft") => ({
  address: null as string | null,
  listing: { parcels: [], spaces: [], ...listing },
  state: { publication, revision },
});
const page = (items: object[]) => ({ items, next_page_token: null }) as never;

const shown = () =>
  render(
    <NextIntlClientProvider locale="ko" messages={{ ...koMessages, ...listingMessages }}>
      <QueryClientProvider client={new QueryClient()}>
        <MyListings />
      </QueryClientProvider>
    </NextIntlClientProvider>,
  );

afterEach(() => vi.unstubAllGlobals());

it("tells one listing from another by the part it offers, its price and its address", async () => {
  const pnu = "9999900101100010002";
  const listing = {
    listing_id: "one",
    category: "factory",
    deal_type: "sale",
    sale_price_krw: 480_000_000,
    scope: "part",
    parcels: [{ pnu }],
    spaces: [{ pnu, floors: [{ floor_kind: "above_ground", floor_number: 7 }] }],
  };
  vi.mocked(fetchMyListings).mockResolvedValue(
    page([
      { ...row(listing), address: "가상도 가상시 가상동 1-2" },
      row({ ...listing, listing_id: "two" }),
    ]),
  );
  shown();
  expect(await screen.findAllByText("공장 · 매매 · 건물 일부 · 7층 · 4억 8,000만원")).toHaveLength(
    2,
  );
  expect(screen.getByText("가상도 가상시 가상동 1-2")).toBeTruthy();
  // One the platform has no address of yet says so.
  expect(screen.getByText("주소를 확인하고 있어요")).toBeTruthy();
  // Where it stands is said once, over the listings that stand there.
  expect(screen.getAllByText(/아직 안 올렸어요/)).toHaveLength(1);
});

it("names the units its owner offers, so two on one floor are told apart", async () => {
  const pnu = "9999900101100010002";
  const unit = (ho_number: number) => ({
    id: `00000000-0000-8000-8000-000000000${ho_number}`,
    parcel_id: "00000000-0000-8000-8000-000000000009",
    building_id: null,
    building_name: "",
    dong_name: "",
    ho_name: String(ho_number),
    ho_number,
    floor_kind: "above_ground",
    floor_number: 7,
    exclusive_area_m2: 84,
    usage_name: "공장",
    structure_name: "",
  });
  const units = [701, 702, 703].map(unit);
  vi.stubGlobal(
    "fetch",
    vi.fn(async () =>
      Response.json({
        schema_version: "foundation-platform.building_by_pnu_profile.v4",
        pnu,
        source: { table: "gold.building_panel", iceberg_snapshot_id: "1" },
        buildings: [],
        unlinked_units: units,
      }),
    ),
  );
  const of = (listing_id: string, offered: typeof units) =>
    row({
      listing_id,
      category: "factory",
      deal_type: "sale",
      sale_price_krw: 480_000_000,
      scope: "part",
      spaces: offered.map(({ id }) => ({ pnu, unit_id: id })),
    });
  vi.mocked(fetchMyListings).mockResolvedValue(
    page([of("one", units.slice(0, 1)), of("two", units.slice(1, 3))]),
  );
  shown();
  expect(await screen.findByText("공장 · 매매 · 701호 · 7층 · 4억 8,000만원")).toBeTruthy();
  expect(await screen.findByText("공장 · 매매 · 702호 외 1곳 · 4억 8,000만원")).toBeTruthy();
});

it("asks the seller of an imported listing what is offered, and nobody who answered or sells land", async () => {
  const of = (listing_id: string, fields: object, ...stands: [string?, string?]) =>
    row({ listing_id, category: "factory", deal_type: "sale", ...fields }, ...stands);
  vi.mocked(fetchMyListings).mockResolvedValue(
    page([
      of("unsaid", {}, "published", "none"),
      of("unsaid-lease", { deal_type: "lease" }, "published", "none"),
      of("said", { scope: "all" }, "published", "none"),
      of("land", { category: "land" }, "published", "none"),
      of("closed", {}, "closed", "none"),
    ]),
  );
  shown();
  expect(await screen.findAllByText(/무엇을 파나요/)).toHaveLength(1);
  expect(screen.getAllByText(/무엇을 빌려주나요/)).toHaveLength(1);
});

it("puts a closed listing being changed with the others being changed", async () => {
  const listing = { listing_id: "one", category: "land", deal_type: "sale" };
  vi.mocked(fetchMyListings).mockResolvedValue(page([row(listing, "closed", "draft")]));
  shown();
  expect(await screen.findByRole("heading", { name: /아직 안 올렸어요/ })).toBeTruthy();
  expect(screen.getByRole("button", { name: "고친 내용 버리기" })).toBeTruthy();
});
