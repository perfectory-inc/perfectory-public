import * as z from "zod/mini";
import { PNU_PATTERN } from "@/lib/identity/patterns";
import { documentUrl, edgePages } from "./edge-document";

// Published foundation-contracts building_panel / UnitResponse wire shapes. A field the source does not state is left
// out or null, and both read as null (`edge-contract.test.ts` holds every one the record says may be left out).
export const PnuSchema = z.string().check(z.regex(PNU_PATTERN));
export const OfficialPriceHistorySchema = z.array(
  z.object({
    base_date: z.string().check(z.regex(/^[0-9]{8}$/)),
    price_won: z.int().check(z.nonnegative()),
  }),
);
export type OfficialPriceHistory = z.infer<typeof OfficialPriceHistorySchema>;
export const EdgeUnitSchema = z.object({
  id: z.uuid(),
  parcel_id: z.uuid(),
  building_id: z._default(z.nullable(z.uuid()), null),
  building_name: z.string(),
  dong_name: z.string(),
  ho_name: z.string(),
  // The unit number the data normalized from the source's 호명칭 (units lane); null when it has none.
  ho_number: z.nullish(z.int()),
  // The source's floor kind and number (the kind lanes); the screen writes the floor
  // from them (`unit-floor.ts`). A bundle document has only the server-formatted `floor_label`.
  floor_kind: z.nullish(z.string()),
  floor_number: z.nullish(z.int()),
  floor_label: z.optional(z.string()),
  exclusive_area_m2: z._default(z.nullable(z.number().check(z.nonnegative())), null),
  usage_name: z.string(),
  structure_name: z.string(),
  // Only a v2 document embeds a unit's prices; they are served on their own now
  // (`unit-price-edge.ts`), and these are drawn only while that lane does not answer.
  official_price_history: z.optional(OfficialPriceHistorySchema),
});
export const EdgeFloorSchema = z.object({
  floor_row_id: z.string(),
  floor_kind: z.string(),
  floor_number: z._default(z.nullable(z.int().check(z.nonnegative())), null),
  floor_index: z._default(z.nullable(z.int()), null),
});
// One 오수정화시설 the register states; at least one of the three is stated.
export const EdgeSewageFacilitySchema = z.object({
  method_name: z._default(z.nullable(z.string()), null),
  capacity_persons: z._default(z.nullable(z.number().check(z.positive())), null),
  capacity_m3: z._default(z.nullable(z.number().check(z.positive())), null),
});
const EdgeSourceSchema = z.object({
  // What it was made from, not what it says: the table's name changes with the key its rows are kept by.
  table: z.string().check(z.minLength(1)),
  iceberg_snapshot_id: z.string().check(z.minLength(1)),
});
const EdgeBuildingSchema = z.object({
  id: z.uuid(),
  parcel_id: z.uuid(),
  register_pk: z.string(),
  // The register's own word for the title (대장구분명, 일반·집합), from v5 on.
  register_division_name: z.nullish(z.string()),
  // Its own name in the lot (동명칭), from v7 on.
  dong_name: z.nullish(z.string()),
  purpose_code: z._default(z.nullable(z.string()), null),
  structure_code: z._default(z.nullable(z.string()), null),
  // The register's own names for the two codes (표제부 주용도코드명·구조코드명), once the bake
  // carries them; the panel shows a name, never a code.
  purpose_name: z.nullish(z.string()),
  structure_name: z.nullish(z.string()),
  floor_area_m2: z._default(z.nullable(z.number().check(z.positive())), null),
  stories: z._default(z.nullable(z.int().check(z.nonnegative())), null),
  below_ground_floors: z.int().check(z.nonnegative()),
  has_rooftop: z.boolean(),
  rooftop_area_m2: z.nullish(z.number().check(z.nonnegative())),
  // A list of the source's usages in a kind lane; one server-joined string in a bundle document.
  rooftop_usage: z.union([z.array(z.string()), z.string()]),
  built_year: z._default(z.nullable(z.int()), null),
  // From v8 on: a 부속건축물, whose area is in its 주건축물's; 사용승인일, absent where the register wrote only a
  // year; and its height and elevators, absent where the register wrote 0 or nothing.
  is_annex: z.optional(z.boolean()),
  approval_date: z.nullish(z.iso.date()),
  height_m: z.nullish(z.number().check(z.positive())),
  passenger_elevator_count: z.nullish(z.int().check(z.positive())),
  emergency_elevator_count: z.nullish(z.int().check(z.positive())),
  // A 공장, 창고 or 상가's, the most persons first; absent when the register states none. From v6 on.
  sewage_facilities: z.optional(z.array(EdgeSewageFacilitySchema)),
  floors: z.array(EdgeFloorSchema),
  units: z.array(EdgeUnitSchema),
});
// What the registers say of all that stands on the parcel together, each absent where they wrote 0 or nothing. The areas
// of its buildings do not add up to `floor_area_m2`: an annex's is in its main building's. From v8 on.
export const EdgeSiteSchema = z.object({
  floor_area_m2: z.nullish(z.number().check(z.positive())),
  parking_count: z.nullish(z.int().check(z.positive())),
  building_coverage_ratio: z.nullish(z.number().check(z.positive())),
  floor_area_ratio: z.nullish(z.number().check(z.positive())),
});
export const EdgeBuildingProfileSchema = z.object({
  // v3 is v2 without the unit prices; v4 is v2 with the register's names beside its
  // codes; v5 is v4 with the register's division; v6 is v5 with the sewage facilities; v7 is v6
  // with the building's own name; v8 is v7 with what is said of the whole site and more of each
  // building. All are read until v2 is no longer served.
  schema_version: z.enum([
    "foundation-platform.building_by_pnu_profile.v2",
    "foundation-platform.building_by_pnu_profile.v3",
    "foundation-platform.building_by_pnu_profile.v4",
    "foundation-platform.building_by_pnu_profile.v5",
    "foundation-platform.building_by_pnu_profile.v6",
    "foundation-platform.building_by_pnu_profile.v7",
    "foundation-platform.building_by_pnu_profile.v8",
  ]),
  pnu: PnuSchema,
  source: EdgeSourceSchema,
  site: z.optional(EdgeSiteSchema),
  buildings: z.array(EdgeBuildingSchema),
  unlinked_units: z.array(EdgeUnitSchema),
});

export type EdgeBuildingProfile = z.infer<typeof EdgeBuildingProfileSchema>;

const PageSchemaVersionSchema = z.enum([
  "foundation-platform.building_by_pnu_page.v1",
  "foundation-platform.building_by_pnu_page.v2",
  "foundation-platform.building_by_pnu_page.v3",
  "foundation-platform.building_by_pnu_page.v4",
  "foundation-platform.building_by_pnu_page.v5",
]);

// One page of a building document too large for one request: page 1 answers the
// parcel's own path, page n `<pnu>/<n>`; a building cut between pages appears on each, its floors
// on the first. `withheld` says the document could not be served at all, and why.
export const EdgeBuildingPageSchema = z.object({
  schema_version: PageSchemaVersionSchema,
  pnu: PnuSchema,
  source: EdgeSourceSchema,
  page: z.object({ index: z.int().check(z.positive()), count: z.int().check(z.positive()) }),
  // The whole document's, on every page.
  site: z.optional(EdgeSiteSchema),
  buildings: z.array(EdgeBuildingSchema),
  unlinked_units: z.array(EdgeUnitSchema),
  withheld: z.optional(z.string()),
});

export type EdgeBuildingPage = z.infer<typeof EdgeBuildingPageSchema>;

/** What a parcel's building document says stands on it. */
export type ParcelBuildings = Pick<EdgeBuildingProfile, "site" | "buildings" | "unlinked_units">;

/**
 * The document its pages hold, joined in order: consecutive buildings of one id are one building,
 * its floors and units continued.
 */
function joinBuildingPages(pages: EdgeBuildingPage[]): EdgeBuildingProfile {
  const first = pages[0];
  if (first === undefined) throw new Error("building edge document has no pages");
  const buildings: EdgeBuildingProfile["buildings"] = [];
  const unlinked: EdgeBuildingProfile["unlinked_units"] = [];
  for (const page of pages) {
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
  }
  // A page carries the v8 document's fields, cut; joined, it is that document.
  return {
    schema_version: "foundation-platform.building_by_pnu_profile.v8",
    pnu: first.pnu,
    source: first.source,
    site: first.site,
    buildings,
    unlinked_units: unlinked,
  };
}

/** A parcel the register names no building on has no document: none, not a failure. */
export async function fetchBuildingProfile(
  pnu: string,
  signal?: AbortSignal,
): Promise<ParcelBuildings> {
  const url = documentUrl("buildings", pnu);
  const answer = await edgePages(
    "building",
    pnu,
    (page) => `${page ? `${url}/${page}` : url}?schema=2`,
    signal,
  );
  if (answer === undefined) return { buildings: [], unlinked_units: [] };
  const { pages } = answer;
  if (pages.length > 1) {
    return joinBuildingPages(pages.map((page) => EdgeBuildingPageSchema.parse(page)));
  }
  return EdgeBuildingProfileSchema.parse(pages[0]);
}
