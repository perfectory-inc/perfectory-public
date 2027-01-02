import * as z from "zod/mini";
import { PnuSchema } from "@/lib/api/building-edge";
import { parcelLaneDocument } from "@/lib/api/edge-document";
import type { DealKind } from "@/lib/search/data-api";
import measured from "./measured-accuracy.json";
import { ParcelRealTransactionByPnuSchema as Generated } from "./real-transaction.generated";

// A parcel's 국토교통부 실거래 are their own by-PNU document on the parcel edge (`parcel-real-transaction`
// lane): the parcel's own deals. Those of its 법정동 are the data API's (`fetchTownDeals`).
// Amounts are the provider's 만원; a masked lot's deal carries its tier (linked, sole or a listed
// candidate). How often a tier is right is what its 시·도 measured (`accuracyOf`), not the one figure the document carries.
// The document's shape is the schema registry's, narrowed to what the panel reads; this file only extends it.
export const DocumentSchema = z.extend(Generated, { pnu: PnuSchema });

export type RealTransaction = z.infer<typeof DocumentSchema>["real_transaction"];
export type Deal = RealTransaction["transactions"][number];

/** A parcel the lane has no document for (not published yet, or no deal): null, not a failure. */
export async function fetchRealTransaction(
  pnu: string,
  signal?: AbortSignal,
): Promise<RealTransaction | null> {
  const document = await parcelLaneDocument("real-transaction", DocumentSchema, pnu, signal);
  return document?.real_transaction ?? null;
}

/** The tiers of an inferred deal that is this parcel's or its bundle's, not one of several it could be: a band measured sure enough, or no other lot it could be. */
const SETTLED: ReadonlySet<string> = new Set(["linked", "sole"]);

/** A PNU's lot as a 지번: 산 flag, 본번 and 부번 (9999900000203000001 → "산 300-1"). */
export function lotOfPnu(pnu: string): string {
  const main = Number(pnu.slice(11, 15));
  const sub = Number(pnu.slice(15, 19));
  return `${pnu[10] === "2" ? "산 " : ""}${main}${sub > 0 ? `-${sub}` : ""}`;
}

/** Whether the deal was placed by inference, not by the lot the provider wrote: wherever such a deal is shown or counted, it says 「위치 추정」. The data API's deals carry no grade: there the masked lot tells. */
export const isInferred = ({
  place_identity_grade: grade,
  jibun_raw: lot,
}: Partial<Pick<Deal, "place_identity_grade" | "jibun_raw">>): boolean =>
  grade?.startsWith("inferred_") ?? lot?.includes("*") ?? false;

const MEASURED: Record<
  string,
  Record<string, Record<string, { readonly known: number; readonly right: number }>>
> = measured.regions;

/** Of fewer deals than this whose parcel is known, no rate is said. */
const FEWEST_KNOWN = 500;

/** How often a deal of its kind and tier was placed right in the parcel's 시·도, in whole percent: never more than was measured, never 100, and none where too few were known. */
export function accuracyOf(
  { dataset_slug: kind, place_tier: tier }: Deal,
  pnu: string,
): number | undefined {
  const rate = MEASURED[pnu.slice(0, 2)]?.[kind ?? ""]?.[tier ?? ""];
  if (!rate || rate.known < FEWEST_KNOWN) return undefined;
  return Math.min(Math.floor((rate.right * 100) / rate.known), 99);
}

/** Whether it is a 토지 deal, of whose inference nothing is measured yet. */
export const isLandSale = ({ dataset_slug }: Deal): boolean =>
  dataset_slug === "real_transaction_land_trade";

/**
 * The parcel's own deals, and those that may be another parcel's: a masked lot is a candidate on every parcel it could be,
 * and only one settled on this parcel (or its bundle) is this parcel's. `counted` is what 「이 땅의 거래 N건」 says. A
 * cancelled deal is not in its `count`: it is often reported again in parts. Neither are the old deals the document
 * leaves out: any of them may be another parcel's, so with some left out the count is the least there are.
 */
export function splitDeals({ transactions, transactions_omitted: omitted }: RealTransaction) {
  const isOwn = (deal: Deal) => !isInferred(deal) || SETTLED.has(deal.place_tier ?? "");
  const own = transactions.filter(isOwn);
  const maybe = transactions.filter((deal) => !isOwn(deal));
  const standing = own.filter((deal) => !deal.cancelled);
  return {
    own,
    maybe,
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
  cancelled ? undefined : KINDS.get(dataset_slug ?? "");

/** The 지목 whose 법정동's factories and warehouses are shown first when the parcel has no deal of its own. */
export const INDUSTRIAL_LAND: ReadonlySet<string> = new Set(["공장용지", "창고용지"]);
