import type { z } from "zod";
import { PnuSchema } from "@/lib/api/building-edge";
import { parcelLaneDocument } from "@/lib/api/edge-document";
import type { DealKind } from "@/lib/search/data-api";
import { ParcelRealTransactionByPnuSchema as Generated } from "./real-transaction.generated";

// A parcel's 국토교통부 실거래 are their own by-PNU document on the parcel edge (`parcel-real-transaction`
// lane): the parcel's own deals. Those of its 법정동 are the data API's (`fetchTownDeals`).
// Amounts are the provider's 만원; a masked lot's deal carries its tier (linked, sole or a listed
// candidate) and the accuracy its band measured. The document's shape is
// the schema registry's, narrowed to what the panel reads; this file only extends it.
export const DocumentSchema = Generated.extend({ pnu: PnuSchema });

export type RealTransaction = z.infer<typeof DocumentSchema>["real_transaction"] & {
  transactionTotal: number;
};
export type Deal = RealTransaction["transactions"][number];

/** A parcel the lane has no document for (not published yet, or no deal): null, not a failure. */
export async function fetchRealTransaction(
  pnu: string,
  signal?: AbortSignal,
): Promise<RealTransaction | null> {
  const document = await parcelLaneDocument("real-transaction", DocumentSchema, pnu, signal);
  if (document === null) return null;
  return {
    ...document.real_transaction,
    transactionTotal: document.transaction_total ?? document.real_transaction.transactions.length,
  };
}

/** The tiers of a scored masked lot that is settled on this parcel or its bundle: a band measured sure enough, or no other lot it could be. */
const SETTLED: ReadonlySet<string> = new Set(["linked", "sole"]);

/** The measured accuracy as a whole percent, never more than it is and never 100 (0.9957 → 99, 0.4571 → 45), or null when the deal carries none. */
export function accuracyPercent(accuracy: number | null | undefined): number | null {
  return accuracy == null ? null : Math.min(Math.floor(accuracy * 100), 99);
}

/** A PNU's lot as a 지번: 산 flag, 본번 and 부번 (9999900000203000001 → "산 300-1"). */
export function lotOfPnu(pnu: string): string {
  const main = Number(pnu.slice(11, 15));
  const sub = Number(pnu.slice(15, 19));
  return `${pnu[10] === "2" ? "산 " : ""}${main}${sub > 0 ? `-${sub}` : ""}`;
}

/** Whether the deal reached its parcel by inference, not by the lot the provider wrote. */
export function isInferred(grade: string | null | undefined): boolean {
  return grade?.startsWith("inferred_") ?? false;
}

/** Whether an inferred deal is this parcel's, not one of several it could be. */
export const isSettled = ({ place_tier }: Deal): boolean => SETTLED.has(place_tier ?? "");

/** Whether it is a 토지 deal, of whose inference nothing is measured yet. */
export const isLandSale = ({ dataset_slug }: Deal): boolean =>
  dataset_slug === "real_transaction_land_trade";

/**
 * The parcel's own deals, and those that may be another parcel's: a masked lot is a candidate on every parcel it could be,
 * and only one settled on this parcel (or its bundle) is this parcel's. A cancelled deal is not counted: it is often
 * reported again in parts.
 */
export function splitDeals({ transactions, transactionTotal }: RealTransaction) {
  const isOwn = (deal: Deal) => !isInferred(deal.place_identity_grade) || isSettled(deal);
  const own = transactions.filter(isOwn);
  const maybe = transactions.filter((deal) => !isOwn(deal));
  const cancelled = own.filter((deal) => deal.cancelled).length;
  return { own, maybe, cancelled, count: transactionTotal - maybe.length - cancelled };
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
