import { Read, useReads } from "@perfectory/ui/read";
import { type Buildings, type Parcel, parcelQuery } from "@/lib/parcels/parcel";

/**
 * What the register says of all that stands on a parcel together; 0 where nothing stands. Undefined where it leaves it out,
 * and its buildings then do not add up to it either: an annex's area is in its main building's already.
 */
export function ofSite(
  parcel: Parcel | null,
  what: "floor_area_m2" | "parking_count",
): number | undefined {
  const said = parcel?.sections.buildings;
  if (said?.state === "none" || said?.value?.buildings.length === 0) return 0;
  return said?.value?.site?.[what] ?? undefined;
}

/** The same of several parcels together: undefined when one of them is, since the rest would read as all of it. */
export const useOfSites = (
  names: readonly string[],
  what: keyof NonNullable<Buildings["site"]> & Parameters<typeof ofSite>[1],
): Read<number | undefined> =>
  Read.all(useReads(names.map(parcelQuery))).map((read) =>
    read
      .map((parcel) => ofSite(parcel, what))
      .reduce((sum, one) => (sum === undefined || one === undefined ? undefined : sum + one), 0),
  );
