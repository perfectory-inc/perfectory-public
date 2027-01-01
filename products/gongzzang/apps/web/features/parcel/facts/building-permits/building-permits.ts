import type { SectionOf } from "@/lib/parcels/parcel";
import type text from "./ko.json";

export type BuildingPermits = SectionOf<"building_permits">;
type Files = ReturnType<typeof filesOf>;

const all = <Row>(records: readonly Row[], total: number) => ({ records, total });

/**
 * The permit family's files other than the permits themselves, each `{total, records}`, null when the parcel has none: a
 * permit holds its buildings, and a building its floors, which the panel lists as the files they came in.
 */
function filesOf({ records, ...files }: BuildingPermits) {
  const buildings = records.flatMap((permit) => permit.buildings);
  const sum = (of: readonly number[]) => of.reduce((whole, one) => whole + one, 0);
  return {
    ...files,
    building_outlines: all(buildings, sum(records.map(({ building_total }) => building_total))),
    floor_overviews: all(
      buildings.flatMap(({ floors }) => floors),
      sum(buildings.map(({ floor_total }) => floor_total)),
    ),
  };
}

type Words = typeof text;
type Detail = {
  [Key in keyof Files & keyof Words]: {
    key: Key;
    head: readonly string[];
    /** Each has its word under the file's own. */
    fields: readonly (keyof Words[Key])[];
  };
}[keyof Files & keyof Words];

/**
 * The permit family's other files, in the order the panel lists them: each a list of the
 * parcel's rows `{total, records}`, null when it has none. `head` are the record's unlabelled heading
 * fields, `fields` its labelled ones, each in the provider's order.
 */
export const PERMIT_DETAILS = [
  {
    // 주택인허가 기본개요: a housing project's approval, start and use inspection.
    key: "housing_permits",
    head: ["purpose_name", "structure_name"],
    fields: [
      "total_household_count",
      "main_building_count",
      "total_floor_area_m2",
      "approval_date",
      "start_scheduled_date",
      "start_actual_date",
      "use_inspection_scheduled_date",
      "use_inspection_date",
    ],
  },
  {
    key: "building_outlines",
    head: ["main_annex_name", "main_purpose_name", "structure_name", "roof_name"],
    fields: [
      "building_area_m2",
      "total_floor_area_m2",
      "far_floor_area_m2",
      "unit_count",
      "family_count",
      "household_count",
      "passenger_elevator_count",
      "emergency_elevator_count",
    ],
  },
  {
    key: "floor_overviews",
    head: ["floor_kind_name", "floor_number", "main_purpose_name"],
    fields: ["floor_area_m2", "structure_name", "arch_kind_name"],
  },
  {
    key: "temporary_buildings",
    head: ["main_purpose_name", "structure_name"],
    fields: [
      "building_area_m2",
      "total_floor_area_m2",
      "plot_area_m2",
      "ground_floor_count",
      "existence_expiry_date",
    ],
  },
  {
    key: "structures",
    head: ["facility_kind_name", "structure_name"],
    fields: [
      "length",
      "height",
      "area_m2",
      "building_coverage_ratio",
      "zone_name",
      "district_name",
      "precinct_name",
    ],
  },
  {
    key: "major_repairs",
    head: ["major_repair_kind_name", "major_repair_change_name"],
    fields: [],
  },
  {
    key: "site_locations",
    head: ["main_building_name", "land_category_name"],
    fields: ["representative"],
  },
  { key: "annex_parkings", head: ["land_category_name"], fields: ["related_jibun_name"] },
  {
    key: "regular_inspections",
    head: ["inspection_agency_name"],
    fields: ["inspection_start_date", "processed_date"],
  },
] as const satisfies readonly Detail[];

export const PERMIT_DETAIL_DATES: ReadonlySet<string> = new Set([
  "approval_date",
  "start_scheduled_date",
  "start_actual_date",
  "use_inspection_scheduled_date",
  "use_inspection_date",
  "existence_expiry_date",
  "inspection_start_date",
  "processed_date",
]);

export type PermitDetailKey = (typeof PERMIT_DETAILS)[number]["key"];
export type PermitDetailRecord = Readonly<Record<string, unknown>>;

/** A file's list on the parcel, or null when the parcel has none of its rows. */
export function permitDetail(
  permits: BuildingPermits,
  key: PermitDetailKey,
): { readonly total: number; readonly records: readonly PermitDetailRecord[] } | null {
  const listed = filesOf(permits)[key];
  return listed && listed.records.length > 0 ? listed : null;
}

/** Whether the parcel has anything for the 건축인허가 section: a permit or a row of another file. */
export function hasPermitContent(permits: BuildingPermits): boolean {
  return permits.records.length > 0 || PERMIT_DETAILS.some(({ key }) => permitDetail(permits, key));
}
