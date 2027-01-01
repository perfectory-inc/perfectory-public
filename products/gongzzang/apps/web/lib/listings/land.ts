import { isWaiting, useReads } from "@perfectory/ui/read";
import { useAsides } from "@/lib/aside";
import type { Listing } from "@/lib/listings/platform";
import {
  type BuildingSite,
  isAnswered,
  nameOf,
  type Parcel,
  parcelQuery,
  saidOf,
} from "@/lib/parcels/parcel";

/** A parcel a listing names: its place, its area, and the land of the buildings on it (none of an address offered as land). */
interface Named {
  readonly pnu: string;
  readonly place_id: string | null | undefined;
  readonly area_m2: number | null | undefined;
  readonly sites: readonly BuildingSite[] | undefined;
}

export interface Lot {
  readonly pnu: string;
  readonly place_id: string | null;
  /** Null when no record says it. */
  readonly area_m2: number | null;
}

export interface Land {
  /** The named parcels alone (m²). */
  readonly named_m2: number | null;
  /** The other parcels their buildings stand on that go with them. */
  readonly others: readonly Lot[];
  /** Those the seller keeps. */
  readonly kept: readonly Lot[];
  /** The named parcels and `others` together (m²); null when one of them is not known. */
  readonly total_m2: number | null;
}

/** One whose number is not known cannot be named; the land it is of is not whole then (`lot_without_pnu`). */
const lotsOf = (sites: Named["sites"]): Lot[] =>
  (sites ?? [])
    .flatMap(({ lots }) => lots)
    .flatMap(({ pnu, place_id, state, area_m2 }) =>
      pnu && state !== "gone"
        ? [{ pnu, place_id, area_m2: state === "live" ? area_m2 : null }]
        : [],
    );

const isKept = ({ place_id }: Lot, kept: readonly string[]) =>
  place_id !== null && kept.includes(place_id);

/** The parcels the land of `named` counts, by `nameOf`, but for those the seller keeps. */
export const countedIn = (named: Named, kept: readonly string[]): string[] => [
  nameOf(named),
  ...lotsOf(named.sites)
    .filter((lot) => !isKept(lot, kept))
    .map(nameOf),
];

/** Why a building's land is not whole when it is one lot's doing, seen on the lot itself. */
const OF_A_LOT = ["lot_unknown", "lot_without_area"];

/**
 * The land under `named`: them and what else their buildings stand on, each parcel once and none of `counted`; what the
 * seller keeps (`kept`, by place) is told apart. A named parcel is offered whatever `kept` says.
 */
export function landOf(
  named: readonly Named[],
  { counted = [], kept = [] }: { counted?: readonly string[]; kept?: readonly string[] } = {},
): Land {
  const own = new Map(named.map((one) => [nameOf(one), one.area_m2 ?? null]));
  const lots = [
    ...new Map(
      named.flatMap(({ sites }) => lotsOf(sites)).map((lot) => [nameOf(lot), lot]),
    ).values(),
  ].filter((lot) => !own.has(nameOf(lot)) && !counted.includes(nameOf(lot)));
  const others = lots.filter((lot) => !isKept(lot, kept));
  const cut = named.some(({ sites }) =>
    sites?.some(
      ({ land_area_m2, land_area_unknown_reason: why }) =>
        land_area_m2 === null && !OF_A_LOT.includes(why ?? ""),
    ),
  );
  return {
    named_m2: sum([...own.values()]),
    others,
    kept: lots.filter((lot) => isKept(lot, kept)),
    total_m2: cut ? null : sum([...own.values(), ...others.map(({ area_m2 }) => area_m2)]),
  };
}

function sum(areas: readonly (number | null)[]): number | null {
  let total = 0;
  for (const area of areas) {
    if (area === null) return null;
    total += area;
  }
  return total;
}

/** The land of each building on a parcel; undefined when it is not known. */
export const sitesOf = (parcel: Parcel | null | undefined): Named["sites"] =>
  saidOf(parcel, "building_sites") ??
  (parcel && isAnswered(parcel, "building_sites") ? [] : undefined);

/** The land of a listing's parcels; undefined until all it is made of has answered. What could not be read, the panel says. */
export function useListingLand({
  parcels,
  spaces,
  excluded_place_ids: kept,
}: Pick<Listing, "parcels" | "spaces" | "excluded_place_ids">): Land | undefined {
  // Land is offered as it is written: only a building or a unit brings the rest of its land.
  const built = parcels.filter(({ pnu: at }) => spaces.some(({ pnu }) => pnu === at));
  const reads = useReads(parcels.map((lot) => parcelQuery(nameOf(lot))));
  const read = useAsides(reads, "landArea");
  if (reads.some(isWaiting)) return undefined;
  const named = parcels.map((lot, at): Named => {
    const there = read[at];
    return {
      pnu: lot.pnu,
      // A listing just written has no place for a few minutes.
      place_id: lot.place_id ?? there?.place_id,
      area_m2: saidOf(there, "land_register")?.area_m2,
      sites: built.includes(lot) ? sitesOf(there) : [],
    };
  });
  const land = landOf(named, { kept });
  // There may be more of it than what was read.
  return named.some(({ sites }) => !sites) ? { ...land, total_m2: null } : land;
}
