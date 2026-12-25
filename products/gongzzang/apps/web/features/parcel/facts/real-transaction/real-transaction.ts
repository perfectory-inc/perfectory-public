import type { z } from "zod";
import { PnuSchema } from "@/lib/api/building-edge";
import { parcelLaneDocument } from "@/lib/api/edge-document";
import { ParcelRealTransactionByPnuSchema as Generated } from "./real-transaction.generated";

// A parcel's 국토교통부 실거래 are their own by-PNU document on the parcel edge (`parcel-real-transaction`
// lane): the parcel's own deals. Those of its 법정동 are the data API's (`fetchFactoryDeals`).
// Amounts are the provider's 만원; a masked lot's deal carries its tier (linked or a listed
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

/** The tier of a scored masked lot that is settled on this parcel, or on the bundle it was sold in. */
export const LINKED_TIER = "linked";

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

/**
 * The parcel's own deals, and those that may be another parcel's: a masked lot is a candidate on every parcel it could be,
 * and only one settled on this parcel (or its bundle) is this parcel's. A cancelled deal is not counted: it is often
 * reported again in parts.
 */
export function splitDeals({ transactions, transactionTotal }: RealTransaction) {
  const settled = (deal: Deal) =>
    !isInferred(deal.place_identity_grade) || deal.place_tier === LINKED_TIER;
  const own = transactions.filter(settled);
  const maybe = transactions.filter((deal) => !settled(deal));
  const cancelled = own.filter((deal) => deal.cancelled).length;
  return { own, maybe, cancelled, count: transactionTotal - maybe.length - cancelled };
}

/** Whether it is a factory's or a warehouse's sale that stands: what the 법정동's figures are of. */
export const isFactorySale = ({ dataset_slug, cancelled }: Deal): boolean =>
  dataset_slug === "real_transaction_industrial_trade" && !cancelled;

/** The 지목 whose 법정동's factories and warehouses are shown when the parcel has no deal of its own. */
export const INDUSTRIAL_LAND: ReadonlySet<string> = new Set(["공장용지", "창고용지"]);
