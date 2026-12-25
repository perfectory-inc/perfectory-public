import { z } from "zod";
import { PNU_PATTERN } from "@/lib/identity/patterns";
import { env } from "@/lib/public-env";
import { edgeDocument } from "./edge-document";

// Published foundation-contracts building_panel / UnitResponse wire shapes.
export const PnuSchema = z.string().regex(PNU_PATTERN);
export const OfficialPriceHistorySchema = z.array(
  z.object({
    base_date: z.string().regex(/^[0-9]{8}$/),
    price_won: z.number().int().nonnegative(),
  }),
);
export type OfficialPriceHistory = z.infer<typeof OfficialPriceHistorySchema>;
export const EdgeUnitSchema = z.object({
  id: z.string().uuid(),
  parcel_id: z.string().uuid(),
  building_id: z.string().uuid().nullable(),
  building_name: z.string(),
  dong_name: z.string(),
  ho_name: z.string(),
  // The unit number the data normalized from the source's 호명칭 (units lane); null when it has none.
  ho_number: z.number().int().nullish(),
  // The source's floor kind and number (the kind lanes); the screen writes the floor
  // from them (`unit-floor.ts`). A bundle document has only the server-formatted `floor_label`.
  floor_kind: z.string().nullish(),
  floor_number: z.number().int().nullish(),
  floor_label: z.string().optional(),
  exclusive_area_m2: z.number().nonnegative().nullable(),
  usage_name: z.string(),
  structure_name: z.string(),
  // Only a v2 document embeds a unit's prices; they are served on their own now
  // (`unit-price-edge.ts`), and these are drawn only while that lane does not answer.
  official_price_history: OfficialPriceHistorySchema.optional(),
});
export const EdgeFloorSchema = z.object({
  floor_row_id: z.string(),
  floor_kind: z.string(),
  floor_number: z.number().int().nonnegative().nullable(),
  floor_index: z.number().int().nullable(),
});
const EdgeSourceSchema = z.object({
  table: z.literal("gold.building_panel"),
  iceberg_snapshot_id: z.string().min(1),
});
const EdgeBuildingSchema = z.object({
  id: z.string().uuid(),
  parcel_id: z.string().uuid(),
  register_pk: z.string(),
  // The register's own word for the title (대장구분명, 일반·집합), from v5 on.
  register_division_name: z.string().nullish(),
  purpose_code: z.string().nullable(),
  structure_code: z.string().nullable(),
  // The register's own names for the two codes (표제부 주용도코드명·구조코드명), once the bake
  // carries them; the panel shows a name, never a code.
  purpose_name: z.string().nullish(),
  structure_name: z.string().nullish(),
  floor_area_m2: z.number().positive().nullable(),
  stories: z.number().int().nonnegative().nullable(),
  below_ground_floors: z.number().int().nonnegative(),
  has_rooftop: z.boolean(),
  rooftop_area_m2: z.number().nonnegative().nullish(),
  // A list of the source's usages in a kind lane; one server-joined string in a bundle document.
  rooftop_usage: z.union([z.array(z.string()), z.string()]),
  built_year: z.number().int().nullable(),
  floors: z.array(EdgeFloorSchema),
  units: z.array(EdgeUnitSchema),
});
export const EdgeBuildingProfileSchema = z.object({
  // v3 is v2 without the unit prices; v4 is v2 with the register's names beside its
  // codes; v5 is v4 with the register's division. All are read until v2 is no longer served.
  schema_version: z.enum([
    "foundation-platform.building_by_pnu_profile.v2",
    "foundation-platform.building_by_pnu_profile.v3",
    "foundation-platform.building_by_pnu_profile.v4",
    "foundation-platform.building_by_pnu_profile.v5",
  ]),
  pnu: PnuSchema,
  source: EdgeSourceSchema,
  buildings: z.array(EdgeBuildingSchema),
  unlinked_units: z.array(EdgeUnitSchema),
});

export type EdgeBuildingProfile = z.infer<typeof EdgeBuildingProfileSchema>;

const PageSchemaVersionSchema = z.enum([
  "foundation-platform.building_by_pnu_page.v1",
  "foundation-platform.building_by_pnu_page.v2",
]);

// One page of a building document too large for one request: page 1 answers the
// parcel's own path, page n `<pnu>/<n>`; a building cut between pages appears on each, its floors
// on the first. `withheld` says the document could not be served at all, and why.
export const EdgeBuildingPageSchema = z.object({
  schema_version: PageSchemaVersionSchema,
  pnu: PnuSchema,
  source: EdgeSourceSchema,
  page: z.object({ index: z.number().int().positive(), count: z.number().int().positive() }),
  buildings: z.array(EdgeBuildingSchema),
  unlinked_units: z.array(EdgeUnitSchema),
  withheld: z.string().optional(),
});

export type EdgeBuildingPage = z.infer<typeof EdgeBuildingPageSchema>;

/** What a parcel's building document says stands on it. */
export type ParcelBuildings = Pick<EdgeBuildingProfile, "buildings" | "unlinked_units">;

/** The parcel's building document is too large to serve; the bake named why. */
export class BuildingWithheldError extends Error {
  constructor(
    readonly pnu: string,
    readonly reason: string,
  ) {
    super(`buildings for parcel ${pnu} are withheld: ${reason}`);
    this.name = "BuildingWithheldError";
  }
}

function fetchEdge(pnu: string, page: number, signal?: AbortSignal): Promise<unknown> {
  const path = page === 1 ? pnu : `${pnu}/${page}`;
  const url = `${env.NEXT_PUBLIC_BUILDING_EDGE_BASE_URL}/v1/buildings/by-pnu/${path}?schema=2`;
  return edgeDocument("building", url, signal);
}

/**
 * The document its pages hold, joined in order: consecutive buildings of one id are one building,
 * its floors and units continued. Every page must be the same document's: a publish between two
 * page reads fails the read, and the query's retry starts again from page 1.
 */
export function joinBuildingPages(pnu: string, pages: EdgeBuildingPage[]): EdgeBuildingProfile {
  const first = pages[0];
  if (first === undefined) throw new Error("building edge document has no pages");
  if (first.withheld !== undefined) throw new BuildingWithheldError(pnu, first.withheld);
  const buildings: EdgeBuildingProfile["buildings"] = [];
  const unlinked: EdgeBuildingProfile["unlinked_units"] = [];
  pages.forEach((page, at) => {
    if (
      page.pnu !== pnu ||
      page.page.index !== at + 1 ||
      page.page.count !== pages.length ||
      page.source.iceberg_snapshot_id !== first.source.iceberg_snapshot_id ||
      page.withheld !== undefined
    ) {
      throw new Error("building edge pages are not one document's pages in order");
    }
    for (const building of page.buildings) {
      const last = buildings[buildings.length - 1];
      if (last?.id === building.id) {
        buildings[buildings.length - 1] = {
          ...last,
          floors: [...last.floors, ...building.floors],
          units: [...last.units, ...building.units],
        };
      } else {
        buildings.push(building);
      }
    }
    unlinked.push(...page.unlinked_units);
  });
  // A page carries the v5 document's fields, cut; joined, it is that document.
  return {
    schema_version: "foundation-platform.building_by_pnu_profile.v5",
    pnu,
    source: first.source,
    buildings,
    unlinked_units: unlinked,
  };
}

/** A parcel the register names no building on has no document: none, not a failure. */
export async function fetchBuildingProfile(
  pnu: string,
  signal?: AbortSignal,
): Promise<ParcelBuildings> {
  PnuSchema.parse(pnu);
  const body = await fetchEdge(pnu, 1, signal);
  if (body === undefined) return { buildings: [], unlinked_units: [] };
  const paged = PageSchemaVersionSchema.safeParse(
    (body as { schema_version?: unknown } | null)?.schema_version,
  ).success;
  if (!paged) {
    const profile = EdgeBuildingProfileSchema.parse(body);
    if (profile.pnu !== pnu) throw new Error("building edge response PNU disagrees with request");
    return profile;
  }
  // A document too large for one request is its pages: never draw page 1 alone.
  const first = EdgeBuildingPageSchema.parse(body);
  if (first.pnu !== pnu) throw new Error("building edge response PNU disagrees with request");
  if (first.withheld !== undefined) throw new BuildingWithheldError(pnu, first.withheld);
  const rest = await Promise.all(
    Array.from({ length: first.page.count - 1 }, async (_, at) =>
      EdgeBuildingPageSchema.parse(await fetchEdge(pnu, at + 2, signal)),
    ),
  );
  return joinBuildingPages(pnu, [first, ...rest]);
}
