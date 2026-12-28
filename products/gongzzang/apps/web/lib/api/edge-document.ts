import { z } from "zod";
import { publicRead } from "@/lib/http/public-read";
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

const EDGES = {
  parcels: env.NEXT_PUBLIC_PARCEL_EDGE_BASE_URL,
  buildings: env.NEXT_PUBLIC_BUILDING_EDGE_BASE_URL,
  "unit-prices": env.NEXT_PUBLIC_UNIT_PRICE_EDGE_BASE_URL,
};

/**
 * Where a document of the parcel `pnu` names is read: the only address a screen makes out of a number. The edge answers
 * for the place, whichever of its numbers is asked, so the place is not looked up first. `lane` is a parcel fact's own.
 */
export function documentUrl(edge: keyof typeof EDGES, pnu: string, lane?: string): string {
  if (!PNU_PATTERN.test(pnu)) throw new Error(`${lane ?? edge}: not a PNU`);
  return `${EDGES[edge]}/v1/${edge}${lane ? `/${lane}` : ""}/by-pnu/${pnu}`;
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
  const response = await publicRead(url, { signal, headers: { accept: "application/json" } });
  if (response.status === 404) return undefined;
  if (!response.ok) throw new Error(`${name} edge fetch failed: ${response.status}`);
  return { body: await response.json(), through: dataThroughOf(response.headers) };
}

// One page of a document too large for one request: page 1 answers the parcel's own path, page n
// `<pnu>/<n>`. `withheld` says the document could not be served at all, and why.
const PageSchema = z.object({
  pnu: z.string(),
  source: z.object({ iceberg_snapshot_id: z.string() }),
  page: z.object({ index: z.number().int().positive(), count: z.number().int().positive() }),
  withheld: z.string().optional(),
});

/** The parcel's document is too large to serve; the bake named why. */
export class WithheldError extends Error {
  constructor(name: string, pnu: string, reason: string) {
    super(`${name} for parcel ${pnu} is withheld: ${reason}`);
    this.name = "WithheldError";
  }
}

/**
 * Fails a document of another lot than the parcel `pnu`'s. Its 법정동, the first ten digits, may be one the parcel was
 * in before: each kind of document is baked at its own edition of the numbers, and the edge answers for the place.
 */
export function assertSameLot(name: string, written: string, pnu: string): void {
  if (written.slice(10) !== pnu.slice(10))
    throw new Error(`${name} edge response is another lot's`);
}

/**
 * A by-PNU document as it is served: itself alone, or every page of it in order; undefined when the
 * edge has none. The pages must be one document's: a publish between two page reads fails the read,
 * and the query's retry starts again from page 1. `url` names page 1 when given no page. `through` is page 1's,
 * as `edgeAnswer` reads it.
 */
export async function edgePages(
  name: string,
  pnu: string,
  url: (page?: number) => string,
  signal?: AbortSignal,
): Promise<{ pages: unknown[]; through: DataThrough } | undefined> {
  const answer = await edgeAnswer(name, url(), signal);
  if (answer === undefined) return undefined;
  const { body: first, through } = answer;
  assertSameLot(name, z.object({ pnu: z.string() }).parse(first).pnu, pnu);
  if ((first as { page?: unknown } | null)?.page === undefined) return { pages: [first], through };
  const { pnu: written, page, source, withheld } = PageSchema.parse(first);
  if (withheld !== undefined) throw new WithheldError(name, pnu, withheld);
  const rest = await Promise.all(
    Array.from({ length: page.count - 1 }, (_, at) => edgeDocument(name, url(at + 2), signal)),
  );
  const pages = [first, ...rest];
  pages.forEach((body, at) => {
    const of = PageSchema.safeParse(body).data;
    if (
      of?.pnu !== written ||
      of.page.index !== at + 1 ||
      of.page.count !== pages.length ||
      of.source.iceberg_snapshot_id !== source.iceberg_snapshot_id ||
      of.withheld !== undefined
    ) {
      throw new Error(`${name} edge pages are not one document's pages in order`);
    }
  });
  return { pages, through };
}

const isRecord = (value: unknown): value is Record<string, unknown> =>
  typeof value === "object" && value !== null && !Array.isArray(value);

/** `value` with the lists `next` continues, to `depth` levels in; everything else is the same on every page. */
function continued(value: unknown, next: unknown, depth: number): unknown {
  if (Array.isArray(value) && Array.isArray(next)) return [...value, ...next];
  if (depth === 0 || !isRecord(value) || !isRecord(next)) return value;
  return Object.fromEntries(
    Object.entries(value).map(([key, part]) => [key, continued(part, next[key], depth - 1)]),
  );
}

/**
 * A parcel's by-PNU document of one lane on the parcel edge. A parcel the lane has no document for (not
 * published yet, or nothing to say of it) is null, not a failure. One served as pages is read whole: a
 * content field that is a list, and each list directly in one that is an object, goes on on the next page.
 * `through` is as `edgeAnswer` reads it.
 */
export async function parcelLaneDocument<Document extends object>(
  lane: string,
  schema: z.ZodType<Document>,
  pnu: string,
  signal?: AbortSignal,
): Promise<(Document & { through: DataThrough }) | null> {
  const url = documentUrl("parcels", pnu, lane);
  const answer = await edgePages(lane, pnu, (page) => (page ? `${url}/${page}` : url), signal);
  if (answer === undefined) return null;
  const document = schema.parse(answer.pages.reduce((whole, page) => continued(whole, page, 2)));
  return { ...document, through: answer.through };
}
