import type { z } from "zod";
import { PNU_PATTERN } from "@/lib/identity/patterns";
import { env } from "@/lib/public-env";

/**
 * The day (`2026-12-09`) every 시도 of a source dataset is reflected through, by the dataset's name
 * (`land_use_plan`). A dataset with no day is not here: its edition is unknown, and none is guessed.
 */
export type DataThrough = Readonly<Partial<Record<string, string>>>;

/** The parcel edge's `X-Data-Through: land_use_plan=2026-12-09, land_individual_price=2026-11-10`. */
export function dataThroughOf(headers: Headers): DataThrough {
  const said = headers.get("X-Data-Through") ?? "";
  return Object.fromEntries(
    said.split(", ").flatMap((entry) => {
      const [dataset, day] = entry.split("=");
      return dataset && day ? [[dataset, day]] : [];
    }),
  );
}

/** One JSON document off an edge; undefined when the edge has none (404). `name` names the edge in a failure. */
export async function edgeDocument(
  name: string,
  url: string,
  signal?: AbortSignal,
): Promise<unknown> {
  return (await edgeAnswer(name, url, signal))?.body;
}

/** `edgeDocument`, with the day each source dataset in it is reflected through. */
export async function edgeAnswer(
  name: string,
  url: string,
  signal?: AbortSignal,
): Promise<{ body: unknown; through: DataThrough } | undefined> {
  const response = await fetch(url, { signal, headers: { accept: "application/json" } });
  if (response.status === 404) return undefined;
  if (!response.ok) throw new Error(`${name} edge fetch failed: ${response.status}`);
  return { body: await response.json(), through: dataThroughOf(response.headers) };
}

/**
 * A parcel's by-PNU document of one lane on the parcel edge. A parcel the lane has no document for (not
 * published yet, or nothing to say of it) is null, not a failure. `through` is as `edgeAnswer` reads it.
 */
export async function parcelLaneDocument<Document extends { pnu: string }>(
  lane: string,
  schema: z.ZodType<Document>,
  pnu: string,
  signal?: AbortSignal,
): Promise<(Document & { through: DataThrough }) | null> {
  if (!PNU_PATTERN.test(pnu)) throw new Error(`${lane}: not a PNU`);
  const url = `${env.NEXT_PUBLIC_PARCEL_EDGE_BASE_URL}/v1/parcels/${lane}/by-pnu/${pnu}`;
  const answer = await edgeAnswer(lane, url, signal);
  if (answer === undefined) return null;
  const document = schema.parse(answer.body);
  if (document.pnu !== pnu) throw new Error(`${lane} edge response PNU disagrees with request`);
  return { ...document, through: answer.through };
}
