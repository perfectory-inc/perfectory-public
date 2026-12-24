import { isHTTPError } from "ky";
import { apiProxyClient } from "@/lib/api/api-proxy-client.generated";
import type { components } from "@/lib/api/foundation-listing.generated";
import { env } from "@/lib/env";
import { type ListingFilters, toCql2 } from "@/lib/listings/filters";
import { API } from "@/lib/routes";
import { isSignedIn } from "@/lib/session/signed-in";

// The platform's listings, typed from its OpenAPI document (pnpm api:generate).
type Schemas = components["schemas"];
export type Listing = Schemas["Listing"];
export type Parcel = Listing["parcels"][number];
/** A building, a unit or some floors it offers. */
export type Space = Listing["spaces"][number];
/** A listing with what the platform reckons of it: its point, address, area and photos' addresses. */
export type ListingView = Schemas["ListingView"];
export type ListingPage = Schemas["Page_ListingView"];

/**
 * One page of the published listings the filters keep, newest first; `next_page_token` of one asks for the next, and
 * `pnu` for those on that parcel. Anyone reads the platform itself, which shows them the listings whose visibility is
 * public; a signed-in member reads through Gongzzang's API with their token, and the platform shows them what their
 * visibility allows (a verified business also the listings for verified businesses).
 */
export async function fetchListingPage(
  filters: ListingFilters,
  { pnu, page_size, page_token }: { pnu?: string; page_size?: number; page_token?: string } = {},
  signal?: AbortSignal,
): Promise<ListingPage> {
  const filter = toCql2(filters);
  const query = new URLSearchParams({
    ...(page_size && { page_size: String(page_size) }),
    ...(page_token && { page_token }),
    ...(pnu && { pnu }),
    ...(filter && { filter }),
  });
  if (isSignedIn()) {
    return apiProxyClient.listingsCollectionRead.getJson<ListingPage>({
      searchParams: query,
      signal,
    });
  }
  const url = `${env.NEXT_PUBLIC_PLATFORM_API_BASE_URL}/v1/listings?${query}`;
  const response = await fetch(url, { signal });
  if (!response.ok) throw new Error(`listing list failed: ${response.status}`);
  return (await response.json()) as ListingPage;
}

/**
 * The address of the map's listing tiles: the listings the list shows this reader under the same filters, a member's
 * through Gongzzang's API as well. Absolute, since the map asks for them from a worker.
 */
export function listingTilesUrl(filters: ListingFilters): string {
  const filter = toCql2(filters);
  const query = filter ? `?${new URLSearchParams({ filter })}` : "";
  const base = isSignedIn()
    ? `${window.location.origin}${API.proxy.listings}`
    : `${env.NEXT_PUBLIC_PLATFORM_API_BASE_URL}/v1/listings`;
  return `${base}/tiles/{z}/{x}/{y}${query}`;
}

/** The key of a listing's read, the one its panel's view has: whoever reads it shares the answer. */
export const listingPanelKey = (id: string) => ["panel", "listing", "summary", id] as const;

/**
 * One published listing as its reader sees it (as the list); one that is not published (or never was), or that the
 * reader may not see, is `null`, the panel's "not found".
 */
export async function fetchListing(id: string, signal?: AbortSignal): Promise<ListingView | null> {
  if (isSignedIn()) {
    try {
      return await apiProxyClient.listingRead.getJson<ListingView>({ id }, { signal });
    } catch (error) {
      if (isHTTPError(error) && error.response.status === 404) return null;
      throw error;
    }
  }
  const base = env.NEXT_PUBLIC_PLATFORM_API_BASE_URL;
  const response = await fetch(`${base}/v1/listings/${encodeURIComponent(id)}`, { signal });
  if (response.status === 404) return null;
  if (!response.ok) throw new Error(`listing read failed: ${response.status}`);
  return (await response.json()) as ListingView;
}

/** Whether a factory's or warehouse's listing names no building or unit: said on it as a fact. */
export const lacksBuilding = ({ category, spaces }: Pick<Listing, "category" | "spaces">) =>
  (category === "factory" || category === "warehouse") && spaces.length === 0;

/** The words of what it is (`listings.values`): its category, or of one imported without one what it offers. */
export function kindOf({ category, spaces }: Pick<Listing, "category" | "spaces">) {
  if (category) return `Category.${category}` as const;
  if (spaces.length === 0) return "AssetType.land";
  return spaces.every(({ unit_id }) => unit_id) ? "AssetType.unit" : "AssetType.building";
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
