import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { NextIntlClientProvider } from "next-intl";
import { describe, expect, it, vi } from "vitest";
import ErrorPage from "@/app/error";
import { MyListings } from "@/components/listings/my-listings";
import koMessages from "@/lib/i18n/ko.json";
import errorMessages from "@/lib/i18n/messages/error.ko.json";
import gateMessages from "@/lib/i18n/messages/gate.ko.json";
import listingMessages from "@/lib/i18n/messages/listings.ko.json";
import { fetchMyListings } from "@/lib/listings/mutations";

vi.mock("@/lib/listings/mutations", async (original) => ({
  ...(await original<typeof import("@/lib/listings/mutations")>()),
  fetchMyListings: vi.fn(),
}));
vi.mock("@/components/listings/listing-actions", async (original) => ({
  ...(await original<typeof import("@/components/listings/listing-actions")>()),
  ListingActions: ({ of }: { of: { listing: { listing_id: string } } }) => (
    <p>{of.listing.listing_id}</p>
  ),
}));

const renderScreen = (ui: React.ReactNode) =>
  render(
    <NextIntlClientProvider
      locale="ko"
      messages={{ ...koMessages, ...errorMessages, ...gateMessages, ...listingMessages }}
    >
      <QueryClientProvider
        client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}
      >
        {ui}
      </QueryClientProvider>
    </NextIntlClientProvider>,
  );

const page = (listing_id: string, next_page_token: string | null) =>
  ({
    items: [
      {
        listing: { listing_id, category: "land", deal_type: "sale", parcels: [], spaces: [] },
        state: { publication: "published", revision: "none" },
      },
    ],
    next_page_token,
  }) as never;

describe("the next page of a list did not come", () => {
  it("keeps a member's own listings the same way", async () => {
    vi.mocked(fetchMyListings)
      .mockResolvedValueOnce(page("mine", "second"))
      .mockRejectedValueOnce(new Error("503"))
      .mockResolvedValueOnce(page("older", null));
    renderScreen(<MyListings />);
    fireEvent.click(await screen.findByRole("button", { name: "더 보기" }));
    await screen.findByRole("alert");
    expect(screen.getByText("mine")).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "다시 시도" }));
    expect(await screen.findByText("older")).toBeTruthy();
    await waitFor(() => expect(screen.queryByRole("alert")).toBeNull());
  });
});

it("the error page asks the server again", () => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  const retry = vi.fn();
  renderScreen(<ErrorPage error={new Error("503")} retry={retry} />);
  fireEvent.click(screen.getByRole("button", { name: gateMessages.gate.broken.again }));
  expect(retry).toHaveBeenCalled();
});
