// apps/web/lib/api/complexes.ts
import { queryOptions } from "@tanstack/react-query";
import * as z from "zod/mini";
import { publicRead, ReadError } from "@/lib/http/public-read";
import { env } from "@/lib/public-env";
import { IndustrialComplexIndexSchema } from "./complex-index.generated";
import { IndustrialComplexGoldProfileSchema } from "./complex-profile.generated";

/**
 * The industrial-complex index on the profile edge: every complex's list fields and
 * the key of its current Gold profile. `industrial_complex_documents.index_object` in the foundation
 * connection contract; `edge-contract.test.ts` holds this to it. The edge answers `no-cache` with an
 * ETag, so the browser revalidates it (304 while unchanged) rather than downloading it again.
 */
export const COMPLEX_INDEX_PATH = "serving/industrial_complex/index/current.json";
/** A document's public path is its key with this root swapped for the request prefix (`industrial_complex_documents`). */
export const COMPLEX_KEY_ROOT = "serving/industrial_complex/";
export const COMPLEX_REQUEST_PREFIX = "/v1/industrial-complexes/";

export type ComplexIndex = z.infer<typeof IndustrialComplexIndexSchema>;

export function complexDocumentUrl(key: string): string {
  if (!key.startsWith(COMPLEX_KEY_ROOT))
    throw new Error(`complex document key outside ${COMPLEX_KEY_ROOT}`);
  const path = `${COMPLEX_REQUEST_PREFIX}${key.slice(COMPLEX_KEY_ROOT.length)}`;
  return `${env.NEXT_PUBLIC_PROFILE_EDGE_BASE_URL}${path}`;
}

async function edgeJson(path: string, signal?: AbortSignal): Promise<unknown> {
  const response = await publicRead(complexDocumentUrl(path), {
    signal,
    headers: { accept: "application/json" },
  });
  if (!response.ok) throw new ReadError("complex edge fetch", response.status);
  return response.json();
}

async function fetchComplexIndex(signal?: AbortSignal): Promise<ComplexIndex> {
  return IndustrialComplexIndexSchema.parse(await edgeJson(COMPLEX_INDEX_PATH, signal));
}

/** The index under one key: the list, the names on the listings and the map all read this one answer. */
export const complexIndexQuery = queryOptions({
  queryKey: ["complex-index"],
  queryFn: ({ signal }) => fetchComplexIndex(signal),
  // A designation changes on the order of years.
  staleTime: 5 * 60_000,
});

/** A decimal text area as whole square metres, or null when the source stated none. */
export function wholeSquareMetres(value: string | null | undefined): number | null {
  if (value == null || value.trim() === "") return null;
  const area = Number(value);
  return Number.isFinite(area) ? Math.round(area) : null;
}

/**
 * The industrial-complex summary the panel is allowed to draw.
 *
 * Zod's default object mode strips keys the schema does not name, so a column the profile grows
 * tomorrow reaches no card until it is declared here. That is deliberate and is the reason the
 * schema is not `.passthrough()`: a card can only render what this file admits, and `ComplexInfo`
 * is derived from the schema rather than written by hand, so a card reaching for an undeclared
 * column fails to type-check.
 *
 * `nullish` rather than `optional` throughout: the profile carries an absent column as `null`
 * and an older one may omit it, so one branch in the card handles both spellings of "the source did
 * not state this".
 */
/**
 * The facts the complex's notice attachments state, as foundation admits them for the panel
 * (profile revision 2): absent from an older profile and from a complex with none.
 */
export const ComplexDocumentFactsSchema =
  IndustrialComplexGoldProfileSchema.shape.document_facts.def.innerType.def.innerType;
export type ComplexDocumentFacts = z.infer<typeof ComplexDocumentFactsSchema>;

export const ComplexInfoSchema = z.object({
  lakehouse_complex_id: z.string(),
  official_complex_code: z.string(),
  name: z.string(),
  /** The kind, the state of the site and the state of the sale, in the words of the source. */
  kind_raw: z.nullish(z.string()),
  status_raw: z.nullish(z.string()),
  address_text: z.nullish(z.string()),
  area_m2: z.nullish(z.int()),
  management_agency_name: z.nullish(z.string()),
  developer_name: z.nullish(z.string()),
  designated_date: z.nullish(z.string()),
  construction_start_date: z.nullish(z.string()),
  completion_date: z.nullish(z.string()),
  /**
   * Exact decimal text, not a number: the canonical column is `numeric(5,2)` and a JSON number is a
   * double for most clients. `"0.00"` is a real answer — site works that have not started — and is
   * not the same as absent.
   */
  development_progress_percent: z.nullish(z.string()),
  lot_sales_status_raw: z.nullish(z.string()),
  business_period_raw: z.nullish(z.string()),
  designation_basis_law_raw: z.nullish(z.string()),
  development_method_raw: z.nullish(z.string()),
  development_purpose_raw: z.nullish(z.string()),
  invited_industries_raw: z.nullish(z.string()),
  document_facts: z.nullish(ComplexDocumentFactsSchema),
  /** The ids of its parts, for what is asked by where a complex stands: one drawn by its parts stands only there. */
  part_complex_ids: z.nullish(z.array(z.string())),
});

export type ComplexInfo = z.infer<typeof ComplexInfoSchema>;

/**
 * One complex's summary: its index entry names its current profile, which carries the Gold row.
 * A complex the index does not list is null: an answer, not a failure.
 */
async function fetchComplex(
  lakehouseComplexId: string,
  index: ComplexIndex,
  signal?: AbortSignal,
): Promise<ComplexInfo | null> {
  const entry = index.complexes.find((complex) => complex.complex_id === lakehouseComplexId);
  if (entry === undefined) return null;
  const profile = IndustrialComplexGoldProfileSchema.parse(
    await edgeJson(entry.profile_object_key, signal),
  );
  if (profile.complex_id !== lakehouseComplexId)
    throw new Error("complex profile disagrees with the requested complex");
  const { attributes: a } = profile;
  return ComplexInfoSchema.parse({
    ...a,
    lakehouse_complex_id: a.complex_id,
    area_m2: wholeSquareMetres(a.official_area_sqm),
    document_facts: profile.document_facts,
    part_complex_ids: entry.part_complex_ids,
  });
}

/** One complex under its panel's key: one fetch for every screen that shows it. */
export const complexQuery = (id: string) =>
  queryOptions({
    queryKey: ["panel", "complex", "summary", id],
    // The index is a megabyte to read: the one the list or a card has read already is not read again for each panel.
    queryFn: async ({ signal, client }) =>
      fetchComplex(id, await client.fetchQuery(complexIndexQuery), signal),
    // A designation changes on the order of years, and the panel is opened again and again while panning.
    staleTime: 5 * 60_000,
  });
