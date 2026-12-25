/**
 * A member's step names the listing, the step and the version it acts on, so a version written since is refused (412)
 * instead of acted on unseen.
 */

import { describe, expect, it, vi } from "vitest";

const act = vi.fn();
const mine = vi.fn();
vi.mock("@/lib/api/api-proxy-client.generated", () => ({
  apiProxyClient: {
    listingAct: { postJson: (...args: unknown[]) => act(...args) },
    listingsCollectionRead: { getJson: (...args: unknown[]) => mine(...args) },
  },
}));

import { actOnListing, fetchMyListings } from "@/lib/listings/mutations";
import type { Listing } from "@/lib/listings/platform";

describe("actOnListing", () => {
  it("posts the step on the listing with the version it read, and why one is closed", async () => {
    const listing = { listing_id: "0192f0aa-0000-7000-8000-000000000001", version: 3 } as Listing;
    const { listing_id: id } = listing;
    const headers = { "If-Match": '"3"' };
    act.mockResolvedValue({ listing });

    await actOnListing(listing, { step: "submit" });
    await actOnListing(listing, { step: "close", reason: "sold" });

    expect(act).toHaveBeenNthCalledWith(1, { id, step: "submit" }, { headers });
    expect(act).toHaveBeenNthCalledWith(
      2,
      { id, step: "close" },
      { headers, json: { reason: "sold" } },
    );
  });
});

describe("fetchMyListings", () => {
  it("asks one scope's first page, then the page after the token it was given", async () => {
    mine.mockResolvedValue({ items: [], next_page_token: null });

    await fetchMyListings("office", null);
    await fetchMyListings("own", "after");

    expect(mine).toHaveBeenNthCalledWith(1, { searchParams: { view: "organization" } });
    expect(mine).toHaveBeenNthCalledWith(2, {
      searchParams: { view: "mine", page_token: "after" },
    });
  });
});
