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
  vi.stubGlobal(
    "fetch",
    vi.fn(async () =>
      Response.json({ schema_version: "1", pnu, legal_dong: { name: "가상도 가상시 가상동" } }),
    ),
  );
  const listing = {
    listing_id: "one",
    status: "draft",
    category: "factory",
    asset_type: "unit",
    deal_type: "sale",
    sale_price_krw: 480_000_000,
    primary_pnu: pnu,
    scope: "part",
    assets: [
      {
        asset_type: "building",
        pnu,
        part: { floors: [{ floor_kind: "above_ground", floor_number: 7 }] },
      },
    ],
  };
  vi.mocked(fetchMyListings).mockResolvedValue({
    listings: [{ listing, rejection_reason: null }],
    next_cursor: null,
  } as never);
  shown();
  expect(await screen.findByText("공장 · 매매 · 건물 일부 · 7층 · 4억 8,000만원")).toBeTruthy();
  expect(await screen.findByText("가상도 가상시 가상동 1-2")).toBeTruthy();
  // Where it stands is said once, over the listings that stand there.
  expect(screen.getAllByText(/아직 안 올렸어요/)).toHaveLength(1);
});

it("asks the seller of an imported listing what is offered, and nobody who answered or sells land", async () => {
  const row = (listing_id: string, fields: Record<string, unknown>) => ({
    listing: {
      listing_id,
      status: "published",
      published_at: "2026-12-01T00:00:00Z",
      category: "factory",
      asset_type: "building",
      deal_type: "sale",
      ...fields,
    },
    rejection_reason: null,
  });
  vi.mocked(fetchMyListings).mockResolvedValue({
    listings: [
      row("unsaid", {}),
      row("unsaid-lease", { deal_type: "lease" }),
      row("said", { scope: "all" }),
      row("land-listed", { assets: [{ asset_type: "land" }, { asset_type: "building" }] }),
      row("land", { category: "land" }),
      row("closed", { status: "closed" }),
    ],
    next_cursor: null,
  } as never);
  shown();
  expect(await screen.findAllByText(/무엇을 파나요/)).toHaveLength(1);
  expect(screen.getAllByText(/무엇을 빌려주나요/)).toHaveLength(1);
});
