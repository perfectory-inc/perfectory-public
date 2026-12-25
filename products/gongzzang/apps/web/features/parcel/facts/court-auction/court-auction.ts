import type { z } from "zod";
import { PnuSchema } from "@/lib/api/building-edge";
import { parcelLaneDocument } from "@/lib/api/edge-document";
import { ParcelCourtAuctionByPnuSchema as Generated } from "./court-auction.generated";

// A parcel's 법원경매 (court auctions) are their own by-PNU document on the parcel edge (`parcel-court-auction` lane), apart from
// the parcel document, mirroring the 공매 lane, with the parcel's 매각결과 beside its items in progress. The panel shows the
// source's own words. The document's shape is the foundation's schema registry's: the generated schema is its current
// revision narrowed to what this panel reads, accepting every revision of the major, so this file only extends it.
// `source_attribution` stays in the document but is not shown.
export const DocumentSchema = Generated.extend({ pnu: PnuSchema });

/** `receivedOn`: the day the court's list was last received whole; undefined when no day is known. */
export type CourtAuction = z.infer<typeof DocumentSchema>["court_auction"] & {
  receivedOn?: string;
};
export type CourtAuctionRound = CourtAuction["rounds"][number];
export type CourtAuctionSaleResult = NonNullable<CourtAuction["sale_results"]>[number];

/** Today's date in Korea (the court's sale dates are KST calendar dates), as `YYYY-MM-DD`. */
export function todayKst(now: Date = new Date()): string {
  return new Date(now.getTime() + 9 * 3_600_000).toISOString().slice(0, 10);
}

/**
 * The items with no 매각결과 yet: the document keeps an item until the court takes it off its list, so one
 * whose sale date has a result is dropped here. One whose date passed without a result stays: nobody knows how it went.
 */
export function unsettled(auction: CourtAuction): CourtAuction {
  const settled = new Set(
    (auction.sale_results ?? []).map((sold) => `${itemOf(sold)} ${sold.sale_date}`),
  );
  return {
    ...auction,
    rounds: auction.rounds.filter((round) => !settled.has(`${itemOf(round)} ${round.sale_date}`)),
  };
}

/** What the court sells as one: a case's 물건번호. Several of its 목록 may lie on one parcel. */
export const itemOf = (row: { case_no: string; property_seq?: number | null }): string =>
  `${row.case_no}-${row.property_seq ?? 0}`;

/** A parcel with no 법원경매 is not served: 404 is "none" (null), not a failure. */
export async function fetchCourtAuction(
  pnu: string,
  signal?: AbortSignal,
): Promise<CourtAuction | null> {
  const document = await parcelLaneDocument("court-auction", DocumentSchema, pnu, signal);
  if (document === null) return null;
  return {
    ...unsettled(document.court_auction),
    receivedOn: document.through.court_auction_item,
  };
}
