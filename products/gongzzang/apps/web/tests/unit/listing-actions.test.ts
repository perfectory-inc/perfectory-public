/**
 * A member's transition names the platform's `{id}:{action}` and the version it acts on, so a version written since is
 * refused (412) instead of acted on unseen.
 */

import { describe, expect, it, vi } from "vitest";

const act = vi.fn();
const mine = vi.fn();
vi.mock("@/lib/api/api-proxy-client.generated", () => ({
  apiProxyClient: {
    listingAct: { postJson: (...args: unknown[]) => act(...args) },
    listingMine: { getJson: (...args: unknown[]) => mine(...args) },
  },
}));

import { actOnListing, fetchMyListings } from "@/lib/listings/mutations";
import type { Listing } from "@/lib/listings/platform";

describe("actOnListing", () => {
  it("posts the action on the listing's id with the version it read", async () => {
    const listing = { listing_id: "0192f0aa-0000-7000-8000-000000000001", version: 3 } as Listing;
    act.mockResolvedValue({ ...listing, version: 4, status: "in_review" });

    await actOnListing(listing, "submit");

    expect(act).toHaveBeenCalledWith(
      { id: "0192f0aa-0000-7000-8000-000000000001:submit" },
      { headers: { "If-Match": '"3"' } },
    );
  });
});

describe("fetchMyListings", () => {
  it("asks one scope's first page, then the page after the cursor it was given", async () => {
    mine.mockResolvedValue({ listings: [], next_cursor: null });

    await fetchMyListings("office", null);
    await fetchMyListings("own", "1734650000000000.0192f0aa-0000-7000-8000-000000000001");

    expect(mine).toHaveBeenNthCalledWith(1, { searchParams: { scope: "office" } });
    expect(mine).toHaveBeenNthCalledWith(2, {
      searchParams: {
        scope: "own",
        cursor: "1734650000000000.0192f0aa-0000-7000-8000-000000000001",
      },
    });
  });
});
