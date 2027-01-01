/** A member's listing reads and writes, answered by the platform's listing service: a refusal is its `PlatformError`. */

import { PlatformError } from "@perfectory/platform";
import {
  type Answered,
  agreeToCoBrokerage,
  type CloseReason,
  closeListing,
  createListing as create,
  discardListing,
  editListing as edit,
  type ListingState,
  listingStillOffered,
  postingRestriction,
  publishListing,
  listing as readListing,
  listings as readListings,
  submitListing,
  withdrawListing,
} from "@perfectory/platform/listing";
import type { Once } from "@perfectory/ui/send";
import { infiniteQueryOptions, type QueryClient, queryOptions } from "@tanstack/react-query";
import type { Listing, ListingCard, ListingView } from "@/lib/listings/platform";
import { createListingBody, editListingBody, type SaidAnswers } from "@/lib/listings/schema";

export type { CloseReason, ListingState } from "@perfectory/platform/listing";

/** A listing as its owner, office or business reads it: its newest version, where it stands and its photos signed. */
export type MyListing = ListingView & { readonly state: ListingState };

/** One of the caller's listings as their list says it, and where it stands. */
export type MyCard = ListingCard & { readonly state: ListingState };

/** One page of the caller's listings. */
export interface MyListings {
  readonly items: readonly MyCard[];
  readonly next_page_token: string | null;
}

/** Until when reports keep the caller from listing, and what they were for. */
export interface Restriction {
  readonly until: string;
  readonly reasons: readonly string[];
  readonly told: readonly string[];
}

/** What keeps the caller from listing for `organization_id`; null when nothing does. */
export const restrictionQuery = (organization_id: string) =>
  queryOptions({
    queryKey: ["posting-restriction", organization_id],
    queryFn: async ({ signal }): Promise<Restriction | null> => {
      const { data } = await postingRestriction({ path: { organization_id }, signal });
      const { restricted_until: until, reasons, told } = data;
      return until === null ? null : { until, reasons, told };
    },
  });

/** Whose listings a member's list reads: their own, or their offices' and businesses'. */
export type MyListingsScope = "own" | "office";

/** The query key of one scope's list. */
export const myListingsKey = (scope: MyListingsScope) => ["listings-mine", scope] as const;

/**
 * After a listing changed: all that was read of listings is read again, what is on the screen now and the map's list
 * and the panels as they open. A key that holds listings has a word that starts with `listing`.
 */
export const rereadListings = (client: QueryClient): Promise<void> =>
  client.invalidateQueries({
    predicate: ({ queryKey }) =>
      queryKey.some((part) => typeof part === "string" && part.startsWith("listing")),
  });

const VIEW = { own: "mine", office: "organization" } as const satisfies Record<
  MyListingsScope,
  string
>;

/** One page of a member's list, the one `page_token` names (the page before's `next_page_token`). */
export async function fetchMyListings(
  scope: MyListingsScope,
  page_token: string | null,
): Promise<MyListings> {
  const { data } = await readListings({
    query: { view: VIEW[scope], ...(page_token && { page_token }) },
  });
  // Its owner and office are always told where it stands.
  return data as MyListings;
}

/** A member's list, one page at a time. */
export const myListingsQuery = (scope: MyListingsScope) =>
  infiniteQueryOptions({
    queryKey: myListingsKey(scope),
    queryFn: ({ pageParam }) => fetchMyListings(scope, pageParam),
    initialPageParam: null as string | null,
    getNextPageParam: (page) => page.next_page_token,
  });

/**
 * What a member does with a listing besides writing it: an office's change goes out at once, a direct one's to review
 * and back, a change is given up, and one that is out ends, for a reason.
 */
export type MemberAction =
  | { readonly step: "publish" | "submit" | "withdraw" | "discard" }
  | { readonly step: "close"; readonly reason: CloseReason };

const STEPS = {
  publish: publishListing,
  submit: submitListing,
  withdraw: withdrawListing,
  discard: discardListing,
};

/** The one version of a listing a change is of; the service answers 412 once there is another. */
const thisVersion = ({ listing_id, version }: Listing) => ({
  path: { listing_id },
  headers: { "If-Match": `"${version}"` },
});

/** A step (`POST /listings/{id}/{step}`) of the version `listing` is. */
export async function actOnListing(
  listing: Listing,
  action: MemberAction,
  once?: Once,
): Promise<ListingView> {
  const { path, headers } = thisVersion(listing);
  const at = { path, headers: { ...headers, ...once } };
  const { data } = await (action.step === "close"
    ? closeListing({ ...at, body: { reason: action.reason } })
    : STEPS[action.step](at));
  return data;
}

/**
 * A new draft (`POST /listings?organization_id=…`): the answers as the listing contract's fields; the platform
 * sets the deal's way from who lists it. Sent again under the same `key`, it is the listing already made.
 */
export async function createListing(
  values: SaidAnswers,
  organization_id: string,
  key: string,
): Promise<ListingView> {
  const { data } = await create({
    query: { organization_id },
    body: createListingBody(values),
    headers: { "Idempotency-Key": key },
  });
  return data;
}

/** The query key of a listing's newest version. */
export const newestListingKey = (id: string) => ["listing-newest", id] as const;

/** A listing's newest version, wherever it stands: its owner's and office's alone. */
export async function fetchNewestListing(id: string): Promise<MyListing | null> {
  try {
    const { data } = await readListing({ path: { listing_id: id }, query: { view: "mine" } });
    return data as MyListing;
  } catch (error) {
    if (error instanceof PlatformError && error.status === 404) return null;
    throw error;
  }
}

export const newestListingQuery = (id: string) =>
  queryOptions({ queryKey: newestListingKey(id), queryFn: () => fetchNewestListing(id) });

/** An edit (`PUT /listings/{id}`) of the version `listing` is. */
export async function editListing(listing: Listing, values: SaidAnswers): Promise<ListingView> {
  const { data } = await edit({
    ...thisVersion(listing),
    body: editListingBody(listing, values),
  });
  return data;
}

/** Whether an office's listing is sold together with the platform's brokerage. */
export async function agreeToShare(listing_id: string, agreed: boolean): Promise<void> {
  await agreeToCoBrokerage({ path: { listing_id }, body: { agreed } });
}

/** 「네, 내놓고 있어요」: asked again a month later. */
export const sayStillOffered = async (listing_id: string, headers: Once): Promise<Answered> =>
  (await listingStillOffered({ path: { listing_id }, body: {}, headers })).data;
