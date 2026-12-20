/**
 * A member's transition names the platform's `{id}:{action}` and the version it acts on, so a version written since is
 * refused (412) instead of acted on unseen.
 */

import { describe, expect, it, vi } from "vitest";

const act = vi.fn();
vi.mock("@/lib/api/api-proxy-client.generated", () => ({
  apiProxyClient: { listingAct: { postJson: (...args: unknown[]) => act(...args) } },
}));

import { actOnListing } from "@/lib/listings/mutations";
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
