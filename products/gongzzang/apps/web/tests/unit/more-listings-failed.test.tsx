import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { NextIntlClientProvider } from "next-intl";
import { afterEach, describe, expect, it, vi } from "vitest";
import ErrorPage from "@/app/error";
import { ListingCardList } from "@/components/listings/listing-card-list";
import { MyListings } from "@/components/listings/my-listings";
import koMessages from "@/lib/i18n/ko.json";
import gateMessages from "@/lib/i18n/messages/gate.ko.json";
import listingMessages from "@/lib/i18n/messages/listings.ko.json";
import { fetchMyListings } from "@/lib/listings/mutations";
import { fetchListingPage } from "@/lib/listings/platform";

vi.mock("@/lib/listings/platform", async (original) => ({
  ...(await original<typeof import("@/lib/listings/platform")>()),
  fetchListingPage: vi.fn(),
}));
vi.mock("@/lib/listings/mutations", async (original) => ({
  ...(await original<typeof import("@/lib/listings/mutations")>()),
  fetchMyListings: vi.fn(),
}));
vi.mock("@/components/listings/listing-card", () => ({
  ListingCard: ({ data }: { data: { listing_id: string } }) => <p>{data.listing_id}</p>,
}));
vi.mock("@/components/listings/listing-actions", async (original) => ({
  ...(await original<typeof import("@/components/listings/listing-actions")>()),
  ListingActions: ({ of }: { of: { listing: { listing_id: string } } }) => (
    <p>{of.listing.listing_id}</p>
  ),
}));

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

const renderScreen = (ui: React.ReactNode) =>
  render(
    <NextIntlClientProvider
      locale="ko"
      messages={{ ...koMessages, ...gateMessages, ...listingMessages }}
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
  afterEach(() => vi.unstubAllGlobals());

  it("keeps the listings read, asks no more by itself, and asks again on 다시 시도", async () => {
    vi.stubGlobal("IntersectionObserver", InView);
    vi.mocked(fetchListingPage)
      .mockResolvedValueOnce(page("first", "second"))
      .mockRejectedValueOnce(new Error("503"))
      .mockResolvedValueOnce(page("later", null));
    renderScreen(<ListingCardList />);
    expect((await screen.findByRole("alert")).textContent).toContain(
      "다음 매물을 불러오지 못했어요",
    );
    expect(screen.getByText("first")).toBeTruthy();
    expect(fetchListingPage).toHaveBeenCalledTimes(2);

    fireEvent.click(screen.getByRole("button", { name: "다시 시도" }));
    expect(await screen.findByText("later")).toBeTruthy();
    expect(screen.queryByRole("alert")).toBeNull();
  });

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
