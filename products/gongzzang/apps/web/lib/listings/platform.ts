import { clientFor, PlatformError, RELAY_BASE } from "@perfectory/platform";
import {
  type Listing,
  type ListingCount,
  type ListingsData,
  type ListingView,
  listing as listingCall,
  listingComplexCounts,
  listingCount,
  listings,
  type PageListingView,
  type Parcel,
  type Space,
} from "@perfectory/platform/listing";
import { publicRead } from "@/lib/http/public-read";
import { type ListingFilters, toCql2 } from "@/lib/listings/filters";
import { env } from "@/lib/public-env";
import { isSignedIn } from "@/lib/session/signed-in";

export type { Listing, ListingCount, ListingView, Parcel, Space };
export type ListingPage = PageListingView;

const PUBLIC_BASE = env.NEXT_PUBLIC_PLATFORM_API_BASE_URL;
const anyone = clientFor(PUBLIC_BASE, publicRead);
/**
 * Whom a read is for. Anyone asks the platform itself, whose edge keeps the answer; a member asks through the web's
 * relay with their token, and the platform shows them what each listing's visibility allows.
 */
const by = (): By => (isSignedIn() ? {} : { client: anyone });
export type By = { readonly client?: ReturnType<typeof clientFor> };

/** Where and which: the box of the map in view, and the filters. */
export interface ListingsWanted {
  readonly filters?: ListingFilters;
  /** `west,south,east,north`; everywhere without it. */
  readonly box?: string | null;
}

const asked = ({ filters = {}, box }: ListingsWanted) => {
  const filter = toCql2(filters);
  return { ...(filter && { filter }), ...(box && { bbox: box }) };
};

/** One page of the published listings wanted, newest first unless `sort` says; `next_page_token` asks for the next. */
export async function fetchListingPage(
  wanted: ListingsWanted,
  more: Pick<NonNullable<ListingsData["query"]>, "pnu" | "sort" | "page_size" | "page_token"> = {},
  signal?: AbortSignal,
  as: By = by(),
): Promise<ListingPage> {
  const query = { ...asked(wanted), ...more };
  return (await listings({ ...as, query, ...(signal && { signal }) })).data;
}

/** How many listings are wanted there, and how many more only a verified business sees (whatever the filters). */
export async function fetchListingCount(
  wanted: ListingsWanted,
  signal?: AbortSignal,
  as: By = by(),
): Promise<ListingCount> {
  return (await listingCount({ ...as, query: asked(wanted), ...(signal && { signal }) })).data;
}

/** How many listings this reader finds standing in each complex; one that has none is not in it. */
export async function fetchComplexCounts(signal?: AbortSignal): Promise<Map<string, number>> {
  const { data } = await listingComplexCounts({ ...by(), ...(signal && { signal }) });
  return new Map(data.map(({ enclosing_complex_id, count }) => [enclosing_complex_id, count]));
}

/**
 * The address of the map's listing tiles: the listings the list shows this reader under the same filters. Absolute,
 * since the map asks for them from a worker.
 */
export function listingTilesUrl(filters: ListingFilters): string {
  const filter = toCql2(filters);
  const query = filter ? `?${new URLSearchParams({ filter })}` : "";
  const base = isSignedIn() ? `${window.location.origin}${RELAY_BASE}` : PUBLIC_BASE;
  return `${base}/v1/listings/tiles/{z}/{x}/{y}${query}`;
}

/** The key of a listing's read, the one its panel's view has: whoever reads it shares the answer. */
export const listingPanelKey = (id: string) => ["panel", "listing", "summary", id] as const;

export const listingQuery = (id: string) => ({
  queryKey: listingPanelKey(id),
  queryFn: ({ signal }: { signal: AbortSignal }) => fetchListing(id, signal),
  staleTime: 60_000,
});

/**
 * One published listing as its reader sees it (as the list, unless `as` says who reads); one that is not published (or
 * never was), or that the reader may not see, is `null`, the panel's "not found".
 */
export async function fetchListing(
  id: string,
  signal?: AbortSignal,
  as: By = by(),
): Promise<ListingView | null> {
  try {
    const call = { ...as, path: { listing_id: id }, ...(signal && { signal }) };
    return (await listingCall(call)).data;
  } catch (error) {
    if (error instanceof PlatformError && error.status === 404) return null;
    throw error;
  }
}

/** Whether a factory's or warehouse's listing names no building or unit: said on it as a fact. */
export const lacksBuilding = ({ category, spaces }: Pick<Listing, "category" | "spaces">) =>
  (category === "factory" || category === "warehouse") && spaces.length === 0;

/** Whether the building register calls what it offers a building in violation: an advertisement must say so. */
export const violatesOn = ({ spaces }: Pick<Listing, "spaces">) =>
  spaces.some((space) => space.violation_on_register);

/** The words of what it is (`listings.values`): its category, or of one imported without one what it offers. */
export function kindOf({ category, spaces }: Pick<Listing, "category" | "spaces">) {
  if (category) return `Category.${category}` as const;
  if (spaces.length === 0) return "AssetType.land";
  return spaces.every(({ unit_id }) => unit_id) ? "AssetType.unit" : "AssetType.building";
}
