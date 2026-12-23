/**
 * A member's listing reads and writes. Each goes through gongzzang-api, which passes it to the platform listing service
 * with the member's own sign-in token; a refusal comes back as ky's `HTTPError` with the platform's `{ detail }` body.
 */

import { isHTTPError } from "ky";
import { apiProxyClient } from "@/lib/api/api-proxy-client.generated";
import type { paths } from "@/lib/api/foundation-listing.generated";
import type { Listing } from "@/lib/listings/platform";
import {
  type CreateListingFormValues,
  type CreateListingResponse,
  CreateListingResponseSchema,
  createListingBody,
  editListingBody,
} from "@/lib/listings/schema";

/** A listing's newest version for its owner, with a short-lived signed address of each of its photos. */
export type NewestListing =
  paths["/v1/listings/{listing_id}/newest"]["get"]["responses"]["200"]["content"]["application/json"];

/** The caller's own listings (`GET /listings/mine`): each one's newest version, with review's reason when it is a rejection. */
export type MyListings =
  paths["/v1/listings/mine"]["get"]["responses"]["200"]["content"]["application/json"];

/** Whose listings a member's list reads: their own, or their offices' and businesses'. */
export type MyListingsScope = "own" | "office";

/** The query key of a member's lists (both scopes), and of one scope's. */
export const MY_LISTINGS_KEY = ["listings-mine"] as const;
export const myListingsKey = (scope: MyListingsScope) => [...MY_LISTINGS_KEY, scope] as const;

/** One page of a member's list, after `cursor` (the page before's `next_cursor`). */
export function fetchMyListings(
  scope: MyListingsScope,
  cursor: string | null,
): Promise<MyListings> {
  return apiProxyClient.listingMine.getJson<MyListings>({
    searchParams: cursor ? { scope, cursor } : { scope },
  });
}

/**
 * The transitions a member makes (the platform's lifecycle): an office's draft published at once, a direct one sent to
 * review, one in any status but closed closed.
 */
export type MemberAction = "publish" | "submit" | "close";

/** A transition (`POST /listings/{id}:{action}`) of the version `listing` is; another version since is `412`. */
export function actOnListing(listing: Listing, action: MemberAction): Promise<Listing> {
  return apiProxyClient.listingAct.postJson<Listing>(
    { id: `${listing.listing_id}:${action}` },
    { headers: { "If-Match": `"${listing.version}"` } },
  );
}

/** Who lists a new draft: an office the member is of (중개), or a business they represent (직거래). */
export type Lister =
  | { readonly kind: "brokerage"; readonly id: string }
  | { readonly kind: "business"; readonly id: string };

/**
 * A new draft (`POST /listings?brokerage_id=…` or `?business_id=…`): the form's values as the listing contract's
 * fields; the platform sets the deal's way from who lists it.
 */
export async function createListing(
  values: CreateListingFormValues,
  photos: readonly string[],
  lister: Lister,
): Promise<CreateListingResponse> {
  const json = await apiProxyClient.listingsCollectionCreate.postJson<unknown>({
    searchParams: { [`${lister.kind}_id`]: lister.id },
    json: { ...createListingBody(values), ...(photos.length > 0 ? { photos } : {}) },
  });
  return CreateListingResponseSchema.parse(json);
}

/** The query key of a listing's newest version. */
export const newestListingKey = (id: string) => ["listing-newest", id] as const;

/** A listing's newest version, whatever its status (`GET /listings/{id}/newest`): its owner's and office's alone. */
export async function fetchNewestListing(id: string): Promise<NewestListing | null> {
  try {
    return await apiProxyClient.listingNewest.getJson<NewestListing>({ id });
  } catch (error) {
    if (isHTTPError(error) && error.response.status === 404) return null;
    throw error;
  }
}

/** An edit (`PUT /listings/{id}`) of the version `listing` is; another version since is `412`. */
export async function editListing(
  listing: Listing,
  values: CreateListingFormValues,
  photos: readonly string[],
): Promise<CreateListingResponse> {
  const json = await apiProxyClient.listingEdit.putJson<unknown>(
    { id: listing.listing_id },
    {
      json: editListingBody(listing, values, photos),
      headers: { "If-Match": `"${listing.version}"` },
    },
  );
  return CreateListingResponseSchema.parse(json);
}
