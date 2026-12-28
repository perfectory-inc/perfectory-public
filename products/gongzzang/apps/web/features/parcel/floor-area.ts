import { useQueries } from "@tanstack/react-query";
import type { Building } from "@/lib/api/buildings";
import type { RegisterMasters } from "./facts/register-masters/register-masters";
import { parcelBuildingsQuery, parcelRegisterMastersQuery } from "./queries";

/**
 * All the floors on a parcel, in ㎡: undefined until both answers are in. A main building's floor area in the register
 * already holds its annexes', so the buildings of a site do not add up to it; the site's own record (총괄표제부) does.
 */
export function floorAreaOf(
  buildings: readonly Pick<Building, "total_area_m2">[] | undefined,
  masters: Pick<RegisterMasters, "records"> | null | undefined,
): number | undefined {
  if (!buildings) return undefined;
  const added = buildings.reduce((sum, { total_area_m2 }) => sum + (total_area_m2 ?? 0), 0);
  if (buildings.length < 2) return added;
  if (masters === undefined) return undefined;
  const said = masters?.records.reduce((sum, one) => sum + Number(one.total_floor_area_m2 ?? 0), 0);
  return said || added;
}

/** The same of several parcels together. */
export function useFloorArea(pnus: readonly string[]): number | undefined {
  const buildings = useQueries({ queries: pnus.map(parcelBuildingsQuery) });
  const masters = useQueries({ queries: pnus.map(parcelRegisterMastersQuery) });
  return pnus.reduce<number | undefined>((sum, _, at) => {
    const area = floorAreaOf(buildings[at]?.data?.buildings, masters[at]?.data);
    return sum === undefined || area === undefined ? undefined : sum + area;
  }, 0);
}
