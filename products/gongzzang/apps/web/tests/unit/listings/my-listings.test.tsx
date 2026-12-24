import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render, screen } from "@testing-library/react";
import { NextIntlClientProvider } from "next-intl";
import { expect, it, vi } from "vitest";
import { MyListings } from "@/components/listings/my-listings";
import koMessages from "@/lib/i18n/ko.json";
import listingMessages from "@/lib/i18n/messages/listings.ko.json";
import { fetchMyListings } from "@/lib/listings/mutations";

vi.mock("@/lib/listings/mutations", async (original) => ({
  ...(await original<typeof import("@/lib/listings/mutations")>()),
  fetchMyListings: vi.fn(),
}));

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
  render(
    <NextIntlClientProvider locale="ko" messages={{ ...koMessages, ...listingMessages }}>
      <QueryClientProvider client={new QueryClient()}>
        <MyListings />
      </QueryClientProvider>
    </NextIntlClientProvider>,
  );
  expect(await screen.findAllByText(/무엇을 파나요/)).toHaveLength(1);
  expect(screen.getAllByText(/무엇을 빌려주나요/)).toHaveLength(1);
});
