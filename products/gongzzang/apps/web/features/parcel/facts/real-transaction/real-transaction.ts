import type { SectionOf } from "@/lib/parcels/parcel";
import type { DealKind } from "@/lib/search/data-api";
import measured from "./measured-accuracy.json";

// A parcel's own 국토교통부 실거래. Those of its 법정동 are another answer (`fetchTownDeals`). Amounts are the provider's 만원.
// How often a deal of a masked lot is placed right is what its 시·도 measured (`accuracyOf`).

export type Deals = SectionOf<"deals">;
export type Deal = Deals["records"][number];

/** How a deal of a masked lot came to this parcel (or its bundle) and not to one of several it could be: a band measured sure enough, or no other lot it could be. */
const SETTLED: ReadonlySet<string> = new Set(["exact", "linked", "sole"]);

/** Whether the deal was placed by inference, not by the lot the provider wrote: wherever such a deal is shown or counted, it says 「위치 추정」. */
export const isInferred = ({ placed }: Pick<Deal, "placed">): boolean => placed !== "exact";
/** The same of a deal of its 법정동, which was placed on no parcel: there the masked lot tells. */
export const isMasked = ({ jibun_raw: lot }: { readonly jibun_raw?: string | null }): boolean =>
  lot?.includes("*") ?? false;

const MEASURED: Record<
  string,
  Record<string, Record<string, { readonly known: number; readonly right: number }>>
> = measured.regions;

/** Of fewer deals than this whose parcel is known, no rate is said. */
const FEWEST_KNOWN = 500;

/** How often a deal of its kind and tier was placed right in the parcel's 시·도, in whole percent: never more than was measured, never 100, and none where too few were known. */
export function accuracyOf({ dataset_slug: kind, placed }: Deal, pnu: string): number | undefined {
  const rate = MEASURED[pnu.slice(0, 2)]?.[kind]?.[placed];
  if (!rate || rate.known < FEWEST_KNOWN) return undefined;
  return Math.min(Math.floor((rate.right * 100) / rate.known), 99);
}

/** Whether it is a 토지 deal, of whose inference nothing is measured yet. */
export const isLandSale = ({ dataset_slug }: Deal): boolean =>
  dataset_slug === "real_transaction_land_trade";

/**
 * The parcel's own deals, and those that may be another parcel's: a masked lot is a candidate on every parcel it could be,
 * and only one settled on this parcel (or its bundle) is this parcel's. `counted` is what 「이 땅의 거래 N건」 says. A
 * cancelled deal is not in its `count`: it is often reported again in parts. Neither are the old deals the answer
 * leaves out: any of them may be another parcel's, so with some left out the count is the least there are.
 */
export function splitDeals({ records, total }: Deals) {
  const isOwn = ({ placed }: Deal) => SETTLED.has(placed);
  const own = records.filter(isOwn);
  const maybe = records.filter((deal) => !isOwn(deal));
  const omitted = total - records.length;
  const standing = own.filter((deal) => !deal.cancelled);
  return {
    own,
    maybe,
    omitted,
    counted: {
      count: standing.length,
      omitted,
      inferred: standing.filter(isInferred).length,
      cancelled: own.length - standing.length,
    },
  };
}

const KINDS: ReadonlyMap<string, DealKind> = new Map([
  ["real_transaction_industrial_trade", "factory"],
  ["real_transaction_land_trade", "land"],
  ["real_transaction_commercial_trade", "commercial"],
]);

/** Which of the 법정동's figures a sale that stands is one of; none of a home, a rent or a cancelled deal. */
export const kindOf = ({ dataset_slug, cancelled }: Deal): DealKind | undefined =>
  cancelled ? undefined : KINDS.get(dataset_slug);

/** The 지목 whose 법정동's factories and warehouses are shown first when the parcel has no deal of its own. */
export const INDUSTRIAL_LAND: ReadonlySet<string> = new Set(["공장용지", "창고용지"]);
