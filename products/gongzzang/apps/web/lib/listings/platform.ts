import type { components } from "@/lib/api/foundation-listing.generated";
import { env } from "@/lib/env";
import { type ListingFilters, toCql2 } from "@/lib/listings/filters";

// The platform's listings (root ADR-0658), typed from its OpenAPI document (pnpm api:generate).
export type Listing = components["schemas"]["Listing"];
export type ListingPage = components["schemas"]["ListingPage"];
export type ListingFeatureCollection = components["schemas"]["ListingFeatureCollection"];

const PAGE_SIZE = 20;
/** The most a page holds (the list's `limit` maximum). */
const MAP_PAGE_SIZE = 100;

/** The list's URL: the filters as its CQL2 `filter` (root ADR-0658 slice 5). */
function listUrl(filters: ListingFilters, limit: number, after: string | undefined): URL {
  const url = new URL(`${env.NEXT_PUBLIC_PLATFORM_API_BASE_URL.replace(/\/$/, "")}/v1/listings`);
  url.searchParams.set("limit", String(limit));
  if (after) url.searchParams.set("after", after);
  const filter = toCql2(filters);
  if (filter) url.searchParams.set("filter", filter);
  return url;
}

/** One page of the published listings the filters keep, newest first, after the listing id `after`. */
export async function fetchListingPage(
  filters: ListingFilters,
  after: string | undefined,
  signal?: AbortSignal,
): Promise<ListingPage> {
  const response = await fetch(listUrl(filters, PAGE_SIZE, after), {
    signal,
    headers: { accept: "application/json" },
  });
  if (!response.ok) throw new Error(`listing list failed: ${response.status}`);
  return (await response.json()) as ListingPage;
}

/**
 * The map's listings: the same list, as GeoJSON, in the box `[west, south, east, north]`, every page of it.
 * shortcut: every page in the box, while listings are few; when they grow the platform serves the same filter as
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
    const url = listUrl(filters, MAP_PAGE_SIZE, after);
    url.searchParams.set("f", "geojson");
    url.searchParams.set("bbox", box.join(","));
    const response = await fetch(url, { signal, headers: { accept: "application/geo+json" } });
    if (!response.ok) throw new Error(`listing map failed: ${response.status}`);
    const page = (await response.json()) as ListingFeatureCollection;
    features.push(...page.features);
    if (!page.next) return { ...page, features, numberReturned: features.length };
    after = page.next;
  }
}

/** One published listing; a listing that is not published (or never was) is `null`, the panel's "not found". */
export async function fetchListing(id: string, signal?: AbortSignal): Promise<Listing | null> {
  const base = env.NEXT_PUBLIC_PLATFORM_API_BASE_URL.replace(/\/$/, "");
  const response = await fetch(`${base}/v1/listings/${encodeURIComponent(id)}`, {
    signal,
    headers: { accept: "application/json" },
  });
  if (response.status === 404) return null;
  if (!response.ok) throw new Error(`listing read failed: ${response.status}`);
  return (await response.json()) as Listing;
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
