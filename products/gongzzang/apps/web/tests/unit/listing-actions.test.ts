/**
 * What a member does with a listing, as it leaves for the platform: a change names the version it is of, so one written
 * since is refused (412) instead of changed unseen, and a new listing carries its key, so it is made once.
 */

import { QueryClient } from "@tanstack/react-query";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { listings } from "@/features/parcel/facts/listings";
import { parcelQuery } from "@/lib/api/parcels";
import {
  actOnListing,
  createListing,
  editListing,
  fetchMyListings,
  fetchNewestListing,
  myListingsKey,
  newestListingKey,
  rereadListings,
} from "@/lib/listings/mutations";
import { type Listing, listingPanelKey } from "@/lib/listings/platform";
import { reportListing } from "@/lib/listings/report";
import type { SaidAnswers } from "@/lib/listings/schema";

const ID = "0192f0aa-0000-7000-8000-000000000001";
const listing = { listing_id: ID, version: 3, parcels: [], spaces: [] } as unknown as Listing;
const PNU = "9999900000100010000";
const values: SaidAnswers = {
  places: [{ pnu: PNU, utilities: {}, spaces: null }],
  category: "land",
  deal_type: "sale",
  scope: "all",
  kept: [],
  visibility: "public",
  advertises: null,
  sale_price_krw: 100_000_000,
  deposit_krw: null,
  monthly_rent_krw: null,
  price_negotiable: false,
  terms: {},
  photos: [],
  description: "",
};
const photos = (...keys: string[]) => ({ photos: keys.map((key) => ({ key, src: "" })) });

const service = vi.fn<typeof fetch>();
beforeEach(() => {
  service.mockReset();
  service.mockImplementation(async () => Response.json({ listing }));
  vi.stubGlobal("fetch", service);
});

/** The last call: its method, address, body, and the two headers that decide what it does. */
function sent() {
  const [address, init] = service.mock.lastCall ?? [];
  const headers = new Headers(init?.headers);
  return {
    call: `${init?.method} ${String(address).replace("/api/platform/v1/listings", "")}`,
    ...(init?.body ? { body: JSON.parse(String(init.body)) } : {}),
    ...(headers.has("if-match") && { version: headers.get("if-match") }),
    ...(headers.has("idempotency-key") && { key: headers.get("idempotency-key") }),
  };
}

it("after a change, all that was read of listings is read again, and nothing else", async () => {
  const held = [
    myListingsKey("own"),
    newestListingKey(ID),
    listingPanelKey(ID),
    listings.query(PNU).queryKey,
    ["listings", "newest", "", ""],
    ["listing-count", "", ""],
  ];
  const client = new QueryClient();
  for (const key of [...held, parcelQuery(PNU).queryKey]) client.setQueryData<unknown>(key, {});
  await rereadListings(client);
  const again = client.getQueryCache().findAll({ predicate: ({ state }) => state.isInvalidated });
  expect(again.map(({ queryKey }) => queryKey)).toEqual(held);
});

describe("a change of a listing", () => {
  it.each(["publish", "submit", "withdraw", "discard"] as const)(
    "%s is of the version read",
    async (step) => {
      await actOnListing(listing, { step });
      expect(sent()).toMatchObject({ call: `POST /${ID}/${step}`, version: '"3"' });
    },
  );

  it("closes it for a reason", async () => {
    await actOnListing(listing, { step: "close", reason: "sold" });
    const body = { reason: "sold" };
    expect(sent()).toMatchObject({ call: `POST /${ID}/close`, version: '"3"', body });
  });

  it("writes its fields with the photos in their order", async () => {
    await editListing(listing, { ...values, ...photos("b", "a") });
    expect(sent()).toMatchObject({
      call: `PUT /${ID}`,
      version: '"3"',
      body: { photos: ["b", "a"], sale_price_krw: 100_000_000 },
    });
  });
});

it("a new listing is an office's, made once under its key", async () => {
  await createListing({ ...values, ...photos("a") }, "org_1", "key_1");
  expect(sent()).toMatchObject({
    call: "POST ?organization_id=org_1",
    key: "key_1",
    body: { category: "land", photos: ["a"] },
  });
  await createListing(values, "org_1", "key_2");
  expect(sent().body).not.toHaveProperty("photos");
});

it("a report carries its reason and its press's key", async () => {
  const body = { reason: "sold", memo: "합성" } as const;
  await reportListing(ID, body, { "Idempotency-Key": "k" });
  expect(sent()).toEqual({ call: `POST /${ID}/reports`, body, key: "k" });
});

describe("a member's own listings", () => {
  it("are asked for a scope and a page at a time", async () => {
    await fetchMyListings("office", null);
    expect(sent().call).toBe("GET ?view=organization");
    await fetchMyListings("own", "after");
    expect(sent().call).toBe("GET ?view=mine&page_token=after");
  });

  it("one that is not theirs, or not there, is none; another refusal is an error", async () => {
    service.mockResolvedValueOnce(Response.json({ code: "no_listing" }, { status: 404 }));
    expect(await fetchNewestListing(ID)).toBeNull();
    expect(sent().call).toBe(`GET /${ID}?view=mine`);
    service.mockResolvedValueOnce(Response.json({ code: "x" }, { status: 503 }));
    await expect(fetchNewestListing(ID)).rejects.toMatchObject({ status: 503, code: "x" });
  });
});
