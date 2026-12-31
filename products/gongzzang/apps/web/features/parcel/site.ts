import { Read, useReads } from "@perfectory/ui/read";
import type { Building, BuildingsResponse } from "@/lib/api/buildings";
import type { RegisterMasters } from "./facts/register-masters/register-masters";
import { parcelBuildingsQuery, parcelRegisterMastersQuery } from "./queries";

type Standing = Pick<BuildingsResponse, "site"> & {
  readonly buildings: readonly Pick<Building, "total_area_m2">[];
};

/**
 * All the floors on a parcel, in ㎡: undefined where the document leaves it out, whose buildings then do not add up to
 * it either. A document from before v8 says nothing of the site, so there it is the 총괄표제부's, or the buildings'
 * added up; undefined until both answers are in, as an annex's area is in its main building's already.
 */
export function floorAreaOf(
  standing: Standing | undefined,
  masters: Pick<RegisterMasters, "records"> | null | undefined,
): number | undefined {
  if (!standing) return undefined;
  const { site, buildings } = standing;
  if (site && buildings.length > 0) return site.floor_area_m2 ?? undefined;
  const added = buildings.reduce((sum, { total_area_m2 }) => sum + (total_area_m2 ?? 0), 0);
  if (buildings.length < 2) return added;
  if (masters === undefined) return undefined;
  const said = masters?.records.reduce((sum, one) => sum + Number(one.total_floor_area_m2 ?? 0), 0);
  return said || added;
}

/** Undefined when one of them is: the rest would read as all of it. */
const together = (counts: readonly (number | undefined)[]) =>
  counts.reduce<number | undefined>(
    (sum, one) => (sum === undefined || one === undefined ? undefined : sum + one),
    0,
  );

/** The same of several parcels together. */
export function useFloorArea(pnus: readonly string[]): Read<number | undefined> {
  const buildings = Read.all(useReads(pnus.map(parcelBuildingsQuery)));
  const masters = Read.all(useReads(pnus.map(parcelRegisterMastersQuery)));
  return Read.all({ buildings, masters }).map((read) =>
    together(pnus.map((_, at) => floorAreaOf(read.buildings[at], read.masters[at]))),
  );
}

/** The cars all of these parcels hold together, as the register counts them: undefined where it does not say. */
export function useParking(pnus: readonly string[]): Read<number | undefined> {
  return Read.all(useReads(pnus.map(parcelBuildingsQuery))).map((read) =>
    together(
      read.map((there) =>
        there?.buildings.length === 0 ? 0 : (there?.site?.parking_count ?? undefined),
      ),
    ),
  );
}
