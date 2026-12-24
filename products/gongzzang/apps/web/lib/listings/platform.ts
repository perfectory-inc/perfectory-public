import { isHTTPError } from "ky";
import { apiProxyClient } from "@/lib/api/api-proxy-client.generated";
import type { components, operations } from "@/lib/api/foundation-listing.generated";
import { env } from "@/lib/env";
import { type ListingFilters, toCql2 } from "@/lib/listings/filters";
import { isSignedIn } from "@/lib/session/signed-in";

// The platform's listings, typed from its OpenAPI document (pnpm api:generate).
export type Listing = components["schemas"]["Listing"];
export type ListingPage = components["schemas"]["ListingPage"];
export type ListingFeatureCollection = components["schemas"]["ListingFeatureCollection"];

const PAGE_SIZE = 20;
/** The most a page holds (the list's `limit` maximum). */
const MAP_PAGE_SIZE = 100;

/** The list's query: the filters as its CQL2 `filter`. */
function listQuery(
  filters: ListingFilters,
  limit: number,
  after: string | undefined,
): URLSearchParams {
  const query = new URLSearchParams({ limit: String(limit) });
  if (after) query.set("after", after);
  const filter = toCql2(filters);
  if (filter) query.set("filter", filter);
  return query;
}

/**
 * A page of the list, in the form `accept` asks for. Anyone reads the platform itself, which shows them the listings
 * whose visibility is public; a signed-in member reads through Gongzzang's API with their token, and the platform
 * shows them what their visibility allows (a verified business also the listings for verified businesses).
 */
async function listPage<T>(
  query: URLSearchParams,
  accept: string,
  signal?: AbortSignal,
): Promise<T> {
  const headers = { accept };
  if (isSignedIn()) {
    return apiProxyClient.listingsCollectionRead.getJson<T>({
      searchParams: query,
      headers,
      signal,
    });
  }
  const url = `${env.NEXT_PUBLIC_PLATFORM_API_BASE_URL}/v1/listings?${query}`;
  const response = await fetch(url, { signal, headers });
  if (!response.ok) throw new Error(`listing list failed: ${response.status}`);
  return (await response.json()) as T;
}

/** One page of the published listings the filters keep, newest first, after the listing id `after`. */
export function fetchListingPage(
  filters: ListingFilters,
  after: string | undefined,
  signal?: AbortSignal,
): Promise<ListingPage> {
  return listPage(listQuery(filters, PAGE_SIZE, after), "application/json", signal);
}

/**
 * The map's listings: the same list, as GeoJSON, in the box `[west, south, east, north]`, every page of it.
 * shortcut: [scale-ledger S37] every page in the box, while listings are few; when they grow the platform serves the same filter as
 * tiles (coordinator decision A) and this becomes a tile source.
 */
export async function fetchListingFeatures(
  filters: ListingFilters,
  box: readonly [number, number, number, number],
  signal?: AbortSignal,
): Promise<ListingFeatureCollection> {
  const features: ListingFeatureCollection["features"] = [];
  let after: string | undefined;
  for (;;) {
    const query = listQuery(filters, MAP_PAGE_SIZE, after);
    query.set("f", "geojson");
    query.set("bbox", box.join(","));
    const page = await listPage<ListingFeatureCollection>(query, "application/geo+json", signal);
    features.push(...page.features);
    if (!page.next) return { ...page, features, numberReturned: features.length };
    after = page.next;
  }
}

/** Where one listing is on the map, for one outside the box or the filters; `null` for one its reader may not see. */
export async function fetchListingFeature(
  id: string,
  signal?: AbortSignal,
): Promise<ListingFeatureCollection["features"][number] | null> {
  const listing = await fetchListing(id, signal);
  if (!listing?.primary_pnu) return null;
  const query = listQuery({ primary_pnu: listing.primary_pnu }, MAP_PAGE_SIZE, undefined);
  query.set("f", "geojson");
  const page = await listPage<ListingFeatureCollection>(query, "application/geo+json", signal);
  return page.features.find(({ properties }) => properties.listing_id === id) ?? null;
}

/**
 * One published listing as its reader sees it (as the list); one that is not published (or never was), or that the
 * reader may not see, is `null`, the panel's "not found".
 */
export async function fetchListing(id: string, signal?: AbortSignal): Promise<Listing | null> {
  if (isSignedIn()) {
    try {
      return await apiProxyClient.listingRead.getJson<Listing>({ id }, { signal });
    } catch (error) {
      if (isHTTPError(error) && error.response.status === 404) return null;
      throw error;
    }
  }
  const base = env.NEXT_PUBLIC_PLATFORM_API_BASE_URL;
  const response = await fetch(`${base}/v1/listings/${encodeURIComponent(id)}`, {
    signal,
    headers: { accept: "application/json" },
  });
  if (response.status === 404) return null;
  if (!response.ok) throw new Error(`listing read failed: ${response.status}`);
  return (await response.json()) as Listing;
}

/** Whether a factory's or warehouse's listing names no building or unit: said on it as a fact, its land being all it names. */
export function lacksBuilding({ category, assets }: Pick<Listing, "category" | "assets">): boolean {
  return (
    (category === "factory" || category === "warehouse") &&
    !assets.some(({ asset_type }) => asset_type !== "land")
  );
}

type ProseNode = { text?: unknown; content?: unknown };

/** The description's text (a ProseMirror document), its blocks joined by spaces: the card's one line. */
export function descriptionText(doc: unknown): string {
  const node = (doc ?? {}) as ProseNode;
  if (typeof node.text === "string") return node.text;
  if (!Array.isArray(node.content)) return "";
  // A paragraph's text runs join as they stand; blocks join with a space.
  const inline = node.content.some((child) => typeof (child as ProseNode)?.text === "string");
  return node.content
    .map(descriptionText)
    .filter((t) => t !== "")
    .join(inline ? "" : " ");
}

export type ShownPhotos =
  operations["shownListingPhotos"]["responses"]["200"]["content"]["application/json"];

/** Signed GETs of the photos of a listing the signed-in member sees that the edge does not serve (it is not public). */
export function fetchShownPhotos(id: string, signal?: AbortSignal): Promise<ShownPhotos> {
  return apiProxyClient.listingShownPhotos.getJson<ShownPhotos>({ id }, { signal });
}
