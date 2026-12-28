import { useQueries } from "@tanstack/react-query";
import { parcelBuildingSitesQuery } from "@/features/parcel";
import { parcelQuery } from "@/lib/api/parcels";
import type { Listing } from "@/lib/listings/platform";
import { parcelPlaceQuery } from "@/lib/parcels/place";
import type { BuildingSites } from "@/lib/search/data-api";

/** A parcel a listing names: its place, its area, and the land of the buildings on it (none of an address offered as land). */
interface Named {
  readonly pnu: string;
  readonly place_id: string | null | undefined;
  readonly area_m2: number | null | undefined;
  readonly sites: BuildingSites | undefined;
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

const lotsOf = (sites: BuildingSites | undefined): Lot[] =>
  (sites?.sites ?? [])
    .flatMap(({ lots }) => lots)
    .filter(({ state }) => state !== "gone")
    .map(({ pnu, place_id = null, state, area_m2 = null }) => ({
      pnu,
      place_id,
      area_m2: state === "live" ? area_m2 : null,
    }));

const isKept = ({ place_id }: Lot, kept: readonly string[]) =>
  place_id !== null && kept.includes(place_id);

/** What a parcel is told apart by: its place, for its number changes; the number alone when the registry knows no place. */
export const parcelKey = ({ pnu, place_id }: Pick<Named, "pnu" | "place_id">): string =>
  place_id ?? pnu;

/** The parcels `sites` counts, by `parcelKey`, but for those the seller keeps. */
export const countedIn = (sites: BuildingSites | undefined, kept: readonly string[]): string[] =>
  sites
    ? [
        parcelKey(sites),
        ...lotsOf(sites)
          .filter((lot) => !isKept(lot, kept))
          .map(parcelKey),
      ]
    : [];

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
  const own = new Map(named.map((one) => [parcelKey(one), one.area_m2 ?? null]));
  const lots = [
    ...new Map(
      named.flatMap(({ sites }) => lotsOf(sites)).map((lot) => [parcelKey(lot), lot]),
    ).values(),
  ].filter((lot) => !own.has(parcelKey(lot)) && !counted.includes(parcelKey(lot)));
  const others = lots.filter((lot) => !isKept(lot, kept));
  const cut = named.some(({ sites }) =>
    sites?.sites.some(
      ({ land_area_m2, land_area_unknown_reason: why }) =>
        land_area_m2 == null && !OF_A_LOT.includes(why ?? ""),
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

/** The land of a listing's parcels and the reads it is made of: `land` is null until they all answered. */
export function useListingLand(
  listing: Pick<Listing, "parcels" | "spaces" | "excluded_place_ids"> | null,
) {
  const pnus = (listing?.parcels ?? []).map(({ pnu }) => pnu);
  const parcels = useQueries({ queries: pnus.map(parcelQuery) });
  // Land is offered as it is written: only a building or a unit brings the rest of its land.
  const built = pnus.filter((at) => listing?.spaces.some(({ pnu }) => pnu === at));
  const sites = useQueries({ queries: built.map(parcelBuildingSitesQuery) });
  // A listing just written has no place for a few minutes.
  const lookups = useQueries({
    queries: (listing?.parcels ?? []).map(({ pnu, place_id }) => ({
      ...parcelPlaceQuery(pnu),
      enabled: !place_id,
    })),
  });
  const reads = [...parcels, ...sites];
  return {
    reads,
    parcels: pnus.length,
    land:
      reads.some(({ isPending }) => isPending) || lookups.some(({ isLoading }) => isLoading)
        ? null
        : landOf(
            pnus.map((pnu, at) => ({
              pnu,
              place_id: listing?.parcels[at]?.place_id ?? lookups[at]?.data?.place_id,
              area_m2: parcels[at]?.data?.characteristics?.area_m2,
              sites: sites[built.indexOf(pnu)]?.data,
            })),
            { kept: listing?.excluded_place_ids },
          ),
    /** Whether a building's land could not be read: there may be more of it than `land` says. */
    unread: sites.some(({ isError }) => isError),
  };
}
