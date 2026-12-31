// apps/web/lib/api/buildings.ts
import * as z from "zod/mini";
import {
  EdgeFloorSchema,
  EdgeSewageFacilitySchema,
  EdgeSiteSchema,
  fetchBuildingProfile,
  type ParcelBuildings,
} from "./building-edge";
import { BuildingUnitSchema } from "./building-units";

export const BuildingSchema = z.object({
  id: z.string(),
  /** The building's own number in the 건축물대장: what a listing names it by. */
  register_pk: z.string(),
  name: z.string(),
  // 대장이 말하지 않은 값은 키가 생략된다 — 0 이나 빈 문자열로
  // 지어내지 않는다.
  purpose: z.nullish(z.string()),
  structure: z.nullish(z.string()),
  total_area_m2: z.nullish(z.number()),
  stories: z.nullish(z.int()),
  below_ground_floors: z.nullish(z.int()),
  built_year: z.nullish(z.int()),
  /** 사용승인일; the register writes only a year for one building in ten. */
  approved_at: z.nullish(z.iso.date()),
  /** 부속건축물: its area is in its 주건축물's already. */
  is_annex: z.optional(z.boolean()),
  height_m: z.nullish(z.number()),
  passenger_elevator_count: z.nullish(z.int()),
  emergency_elevator_count: z.nullish(z.int()),
  /** Absent where the register states none, and for a building that is no 공장, 창고 or 상가. */
  sewage_facilities: z.optional(z.array(EdgeSewageFacilitySchema)),
  /** One line for each use of a floor, so a floor may come several times. */
  floors: z.array(EdgeFloorSchema),
  units: z.array(BuildingUnitSchema),
});

export type Building = z.infer<typeof BuildingSchema>;

export const BuildingsResponseSchema = z.object({
  /** What is said of all that stands on the parcel together, never of one building. */
  site: z.optional(EdgeSiteSchema),
  buildings: z.array(BuildingSchema),
  unlinked_units: z.array(BuildingUnitSchema),
});

export type BuildingsResponse = z.infer<typeof BuildingsResponseSchema>;

export function toBuildingsResponse(profile: ParcelBuildings): BuildingsResponse {
  return {
    site: profile.site,
    buildings: profile.buildings.map((building) => ({
      id: building.id,
      register_pk: building.register_pk,
      // Its own name in the lot (동명칭), empty where the register writes none.
      name: building.dong_name?.trim() ?? "",
      // The register's name for the purpose, never its code (screen labels use source words).
      purpose: building.purpose_name ?? null,
      structure: building.structure_name ?? null,
      total_area_m2: building.floor_area_m2,
      stories: building.stories,
      below_ground_floors: building.below_ground_floors,
      built_year: building.built_year,
      // A source year is not an approval date. It is not invented.
      approved_at: building.approval_date ?? null,
      is_annex: building.is_annex,
      height_m: building.height_m,
      passenger_elevator_count: building.passenger_elevator_count,
      emergency_elevator_count: building.emergency_elevator_count,
      sewage_facilities: building.sewage_facilities,
      floors: building.floors,
      units: building.units,
    })),
    unlinked_units: profile.unlinked_units,
  };
}

export async function fetchBuildings(
  parcelPnu: string,
  signal?: AbortSignal,
): Promise<BuildingsResponse> {
  return toBuildingsResponse(await fetchBuildingProfile(parcelPnu, signal));
}
