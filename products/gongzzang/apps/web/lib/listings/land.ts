import { useQueries } from "@tanstack/react-query";
import { parcelBuildingSitesQuery } from "@/components/panels/parcel/queries";
import { parcelQuery } from "@/lib/api/parcels";
import type { Listing } from "@/lib/listings/platform";
import { isLand } from "@/lib/listings/schema";
import type { BuildingSites } from "@/lib/search/data-api";

/** A parcel a listing names: its area, and the land of the buildings on it (none of an address offered as land). */
interface Named {
  readonly pnu: string;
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

/** The parcels `sites` counts, by today's numbers, but for those the seller keeps. */
export const countedIn = (sites: BuildingSites | undefined, kept: readonly string[]): string[] =>
  sites
    ? [
        sites.pnu,
        ...lotsOf(sites)
          .filter((lot) => !isKept(lot, kept))
          .map(({ pnu }) => pnu),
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
  const own = new Map(named.map(({ pnu, area_m2, sites }) => [sites?.pnu ?? pnu, area_m2 ?? null]));
  const lots = [
    ...new Map(named.flatMap(({ sites }) => lotsOf(sites)).map((lot) => [lot.pnu, lot])).values(),
  ].filter(({ pnu }) => !own.has(pnu) && !counted.includes(pnu));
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
export function useListingLand(listing: Listing | null) {
  const primary = listing?.primary_pnu;
  const on = (listing?.assets ?? []).map((asset) => ({ pnu: asset.pnu ?? primary, asset }));
  const pnus = [...new Set([primary, ...on.map(({ pnu }) => pnu)].flatMap((pnu) => pnu ?? []))];
  const parcels = useQueries({ queries: pnus.map(parcelQuery) });
  // Land is offered as it is written: only a building or a unit brings the rest of its land.
  const built = pnus.filter((at) => on.some(({ pnu, asset }) => pnu === at && !isLand(asset)));
  const sites = useQueries({ queries: built.map(parcelBuildingSitesQuery) });
  const reads = [...parcels, ...sites];
  return {
    reads,
    parcels: pnus.length,
    land: reads.some(({ isPending }) => isPending)
      ? null
      : landOf(
          pnus.map((pnu, at) => ({
            pnu,
            area_m2: parcels[at]?.data?.characteristics?.area_m2,
            sites: sites[built.indexOf(pnu)]?.data,
          })),
          { kept: listing?.excluded_place_ids },
        ),
    /** Whether a building's land could not be read: there may be more of it than `land` says. */
    unread: sites.some(({ isError }) => isError),
  };
}
