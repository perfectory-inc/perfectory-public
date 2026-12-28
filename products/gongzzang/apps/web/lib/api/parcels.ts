// apps/web/lib/api/parcels.ts
//
// Parcel detail reads from the R2 edge, not the serving database. The browser
// fetches the baked by-PNU JSON document through the thin Cloudflare Worker at the parcel edge
// base URL; there is no server hop and no projection database in the path. Every value the panel
// shows is the source's own: names and words as the source gives them, never
// a code translated here.
import { queryOptions } from "@tanstack/react-query";
import { z } from "zod";
import { env } from "@/lib/public-env";
import { type DataThrough, edgeAnswer, edgeDocument } from "./edge-document";
import type { components } from "./foundation-data.generated";

const text = z.string().nullish();
const number = z.number().nullish();

/**
 * The baked edge document, as the bake shapes it (`foundation-contracts` `ParcelByPnuDocument`).
 * Sections the panel does not read stay ignored; a field the bake does not write yet is optional.
 */
const ParcelDocumentSchema = z.object({
  schema_version: z.string(),
  pnu: z.string(),
  // The legal dong the PNU's first ten digits name, from `silver.legal_dong_code`.
  legal_dong: z.object({ name: z.string(), lowest_name: text }).nullish(),
  // The other lines the 토지이용계획 holds of the parcel. Null when that data has no such parcel; left
  // out by a document baked before it carried them.
  regulations: z
    .array(
      z.object({
        zone_code: z.string(),
        zone_name: text,
        // 1 포함, 2 저촉, 3 접함 (토지이용계획).
        inclusion_code: text,
        remark: text,
      }),
    )
    .nullish(),
  zonings: z
    .array(
      z.object({
        zone_code: z.string(),
        zone_name: z.string(),
        // 1 포함, 2 저촉 (토지이용계획); the source's own code, shown by the panel's words for it.
        inclusion_code: text,
      }),
    )
    .nullish(),
  price: z
    .object({
      price_per_m2: z.number().int(),
      base_year: z.number().int(),
      base_month: z.number().int(),
      announced_date: text,
      // Every year the source announced, this one among them; left out by a document baked before it carried them.
      history: z
        .array(z.object({ base_year: z.number().int(), price_per_m2: z.number().int() }))
        .nullish(),
    })
    .nullish(),
  characteristics: z
    .object({
      land_category: text,
      area_m2: number,
      land_use_situation: text,
      terrain_height: text,
      terrain_shape: text,
      road_contact: text,
    })
    .nullish(),
  forest_ledger: z.object({ ownership_kind_name: text, co_owner_count: number }).nullish(),
  transfer_history: z.array(z.object({ reason: text, moved_at: text })).nullish(),
  land_rights: z.array(z.object({ building_name: text, dong_name: text, ho_name: text })).nullish(),
  land_right_total: number,
});

export type ParcelDocument = z.infer<typeof ParcelDocumentSchema> & { through: DataThrough };
/**
 * The zone the parcel is in: one it lies inside, not one that only crosses it, and 일반공업지역 before the 도시지역 that is
 * written beside it (the …001 codes are the whole of what the rest divide).
 */
export const mainZoning = ({ zonings }: ParcelDocument) => {
  const inside = zonings?.filter(({ inclusion_code }) => inclusion_code !== "2") ?? [];
  return inside.find(({ zone_code }) => !zone_code.endsWith("001")) ?? inside[0] ?? zonings?.[0];
};
export type Regulation = NonNullable<ParcelDocument["regulations"]>[number];

/** Parses the edge document; exported for tests that hold the panel to a document shape. */
export function parseParcelDocument(input: unknown, through: DataThrough = {}): ParcelDocument {
  return { ...ParcelDocumentSchema.parse(input), through };
}

/**
 * The lot number a PNU spells: its 11th digit is the 대장 구분 (2 is 임야대장, written 산), then
 * four digits of 본번 and four of 부번, a 부번 of 0 left out. The same rule as dawneer's
 * `consoles/dawneer/web/src/lib/labels.ts`.
 */
export function jibunOf(pnu: string, mountain: string): string {
  const main = Number(pnu.slice(11, 15));
  const sub = Number(pnu.slice(15, 19));
  const lot = sub === 0 ? `${main}` : `${main}-${sub}`;
  return pnu[10] === "2" ? `${mountain} ${lot}` : lot;
}

/** A parcel's address by its lot number: its legal dong's name, when read, and the lot. */
export function parcelAddress(pnu: string, dong: string | undefined, mountain: string): string {
  const jibun = jibunOf(pnu, mountain);
  return dong ? `${dong} ${jibun}` : jibun;
}

/**
 * The name today of the legal dong `pnu` is in, from its 시·도 down: the region registry's, which knows a renumbered
 * region too, where the parcel may have no document yet. Null when no region has the number.
 */
export const dongQuery = (pnu: string) => {
  const code = pnu.slice(0, 10);
  return queryOptions({
    queryKey: ["region", "name", code],
    queryFn: async ({ signal }): Promise<string | null> => {
      const url = `${env.NEXT_PUBLIC_PLATFORM_API_BASE_URL}/v1/regions:lookup?codes=${code}`;
      const body = (await edgeDocument("region", url, signal)) as
        | components["schemas"]["RegionLookupResponse"]
        | undefined;
      return body?.found[0]?.region?.full_name ?? null;
    },
    staleTime: 60 * 60_000,
  });
};

/** A parcel with no document yet is null: an answer, not a failure. */
export async function fetchParcel(
  pnu: string,
  signal?: AbortSignal,
): Promise<ParcelDocument | null> {
  const url = `${env.NEXT_PUBLIC_PARCEL_EDGE_BASE_URL}/v1/parcels/by-pnu/${encodeURIComponent(pnu)}`;
  const answer = await edgeAnswer("parcel", url, signal);
  return answer === undefined ? null : parseParcelDocument(answer.body, answer.through);
}

/** The parcel panel's summary read, under its key: one fetch for every screen that shows the parcel. */
export const parcelQuery = (pnu: string) =>
  queryOptions({
    queryKey: ["panel", "parcel", "summary", pnu],
    queryFn: ({ signal }) => fetchParcel(pnu, signal),
    staleTime: 5 * 60_000,
  });
