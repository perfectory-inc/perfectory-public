/**
 * A member's listing reads and writes. Each goes through gongzzang-api, which passes it to the platform listing service
 * with the member's own sign-in token; a refusal comes back as ky's `HTTPError` with the platform's `{ detail }` body.
 */

import { isHTTPError } from "ky";
import { apiProxyClient } from "@/lib/api/api-proxy-client.generated";
import type { components } from "@/lib/api/foundation-listing.generated";
import type { Listing, ListingView } from "@/lib/listings/platform";
import {
  type CreateListingFormValues,
  createListingBody,
  editListingBody,
} from "@/lib/listings/schema";

type Schemas = components["schemas"];

/** Where a listing stands: what is out of it, and what is being changed. */
export type ListingState = Schemas["ListingState"];

/** A listing as its owner, office or business reads it: its newest version, where it stands and its photos signed. */
export type MyListing = ListingView & { readonly state: ListingState };

/** One page of the caller's listings. */
export interface MyListings {
  readonly items: readonly MyListing[];
  readonly next_page_token: string | null;
}

/** Whose listings a member's list reads: their own, or their offices' and businesses'. */
export type MyListingsScope = "own" | "office";

/** The query key of a member's lists (both scopes), and of one scope's. */
export const MY_LISTINGS_KEY = ["listings-mine"] as const;
export const myListingsKey = (scope: MyListingsScope) => [...MY_LISTINGS_KEY, scope] as const;

const VIEW = { own: "mine", office: "organization" } as const satisfies Record<
  MyListingsScope,
  string
>;

/** One page of a member's list, the one `page_token` names (the page before's `next_page_token`). */
export function fetchMyListings(
  scope: MyListingsScope,
  page_token: string | null,
): Promise<MyListings> {
  return apiProxyClient.listingsCollectionRead.getJson<MyListings>({
    searchParams: { view: VIEW[scope], ...(page_token && { page_token }) },
  });
}

export type CloseReason = Schemas["CloseReason"];

/**
 * What a member does with a listing besides writing it: an office's change goes out at once, a direct one's to review
 * and back, a change is given up, and one that is out ends, for a reason.
 */
export type MemberAction =
  | { readonly step: "publish" | "submit" | "withdraw" | "discard" }
  | { readonly step: "close"; readonly reason: CloseReason };

/** A step (`POST /listings/{id}/{step}`) of the version `listing` is; another version since is `412`. */
export function actOnListing(
  listing: Listing,
  { step, ...closing }: MemberAction,
): Promise<ListingView> {
  return apiProxyClient.listingAct.postJson<ListingView>(
    { id: listing.listing_id, step },
    {
      headers: { "If-Match": `"${listing.version}"` },
      ...(step === "close" && { json: closing }),
    },
  );
}

/**
 * A new draft (`POST /listings?organization_id=…`): the form's values as the listing contract's fields; the platform
 * sets the deal's way from who lists it. Sent again under the same `key`, it is the listing already made.
 */
export function createListing(
  values: CreateListingFormValues,
  photos: readonly string[],
  organization_id: string,
  key: string,
): Promise<ListingView> {
  return apiProxyClient.listingsCollectionCreate.postJson<ListingView>({
    searchParams: { organization_id },
    json: { ...createListingBody(values), ...(photos.length > 0 ? { photos } : {}) },
    headers: { "Idempotency-Key": key },
  });
}

/** The query key of a listing's newest version. */
export const newestListingKey = (id: string) => ["listing-newest", id] as const;

/** A listing's newest version, wherever it stands: its owner's and office's alone. */
export async function fetchNewestListing(id: string): Promise<MyListing | null> {
  try {
    return await apiProxyClient.listingRead.getJson<MyListing>(
      { id },
      { searchParams: { view: "mine" } },
    );
  } catch (error) {
    if (isHTTPError(error) && error.response.status === 404) return null;
    throw error;
  }
}

/** An edit (`PUT /listings/{id}`) of the version `listing` is; another version since is `412`. */
export function editListing(
  listing: Listing,
  values: CreateListingFormValues,
  photos: readonly string[],
): Promise<ListingView> {
  return apiProxyClient.listingEdit.putJson<ListingView>(
    { id: listing.listing_id },
    {
      json: editListingBody(listing, values, photos),
      headers: { "If-Match": `"${listing.version}"` },
    },
  );
}
