import type { components } from "@/lib/api/foundation-listing.generated";
import { env } from "@/lib/env";
import type { StoredFile } from "@/lib/media/photo-src";

// The platform's listings (root ADR-0658), typed from its OpenAPI document (pnpm api:generate).
export type Listing = components["schemas"]["Listing"];
export type ListingPage = components["schemas"]["ListingPage"];

const PAGE_SIZE = 20;

/** One page of the published listings, newest first, after the listing id `after`. */
export async function fetchListingPage(
  after: string | undefined,
  signal?: AbortSignal,
): Promise<ListingPage> {
  const url = new URL(`${env.NEXT_PUBLIC_PLATFORM_API_BASE_URL.replace(/\/$/, "")}/v1/listings`);
  url.searchParams.set("limit", String(PAGE_SIZE));
  if (after) url.searchParams.set("after", after);
  const response = await fetch(url, { signal, headers: { accept: "application/json" } });
  if (!response.ok) throw new Error(`listing list failed: ${response.status}`);
  return (await response.json()) as ListingPage;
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

/**
 * A listing photo's key (`<prefix>/display/sha256/<hex>.<ext>`, the shared media store the import writes
 * to, root ADR-0634) as the stored file it names; `null` for a key of any other shape.
 */
export function storedPhoto(key: string): StoredFile | null {
  const match = /\/display\/sha256\/([0-9a-f]{64})\.([a-z0-9]+)$/.exec(key);
  return match ? { sha256: match[1] as string, media_format: match[2] as string } : null;
}
