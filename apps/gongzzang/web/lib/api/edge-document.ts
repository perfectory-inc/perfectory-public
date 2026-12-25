import type { z } from "zod";
import { env } from "@/lib/env";
import { PNU_PATTERN } from "@/lib/identity/patterns";

/** One JSON document off an edge; undefined when the edge has none (404). `name` names the edge in a failure. */
export async function edgeDocument(
  name: string,
  url: string,
  signal?: AbortSignal,
): Promise<unknown> {
  const response = await fetch(url, { signal, headers: { accept: "application/json" } });
  if (response.status === 404) return undefined;
  if (!response.ok) throw new Error(`${name} edge fetch failed: ${response.status}`);
  return response.json();
}

/**
 * A parcel's by-PNU document of one lane on the parcel edge. A parcel the lane has no document for (not
 * published yet, or nothing to say of it) is null, not a failure.
 */
export async function parcelLaneDocument<Document extends { pnu: string }>(
  lane: string,
  schema: z.ZodType<Document>,
  pnu: string,
  signal?: AbortSignal,
): Promise<Document | null> {
  if (!PNU_PATTERN.test(pnu)) throw new Error(`${lane}: not a PNU`);
  const url = `${env.NEXT_PUBLIC_PARCEL_EDGE_BASE_URL}/v1/parcels/${lane}/by-pnu/${pnu}`;
  const body = await edgeDocument(lane, url, signal);
  if (body === undefined) return null;
  const document = schema.parse(body);
  if (document.pnu !== pnu) throw new Error(`${lane} edge response PNU disagrees with request`);
  return document;
}
