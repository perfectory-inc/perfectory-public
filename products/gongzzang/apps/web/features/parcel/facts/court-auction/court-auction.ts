import * as z from "zod/mini";
import { PnuSchema } from "@/lib/api/building-edge";
import { parcelLaneDocument } from "@/lib/api/edge-document";
import { ParcelCourtAuctionByPnuSchema as Generated } from "./court-auction.generated";

// A parcel's 법원경매 (court auctions) are their own by-PNU document on the parcel edge (`parcel-court-auction` lane), apart from
// the parcel document, mirroring the 공매 lane, with the parcel's 매각결과 beside its items in progress. The panel shows the
// source's own words. The document's shape is the foundation's schema registry's: the generated schema is its current
// revision narrowed to what this panel reads, accepting every revision of the major, so this file only extends it.
// `source_attribution` stays in the document but is not shown.
export const DocumentSchema = z.extend(Generated, { pnu: PnuSchema });

// A document baked before its items and cases stood once in it says both in every 목록. Goes once each is baked again.
const { court_auction } = DocumentSchema.shape;
const Item = court_auction.shape.items.def.innerType.def.innerType.def.element;
const Case = court_auction.shape.cases.def.innerType.def.innerType.def.element;
const ReadSchema = z.extend(DocumentSchema, {
  court_auction: z.extend(court_auction, {
    rounds: z.array(
      z.extend(court_auction.shape.rounds.def.element, {
        photos: z.nullish(Case.shape.photos),
        detail: z.nullish(z.partial(z.extend(Item, Case.shape))),
      }),
    ),
  }),
});

type Served = z.infer<typeof ReadSchema>["court_auction"];

/** Each 목록 with what the document says once of its item and of its case; what was not read of either is absent or null. */
function joinBlocks({ rounds, items, cases, ...auction }: Served) {
  const itemsAt = new Map((items ?? []).map((it) => [`${it.court_office_code} ${itemOf(it)}`, it]));
  const casesAt = new Map((cases ?? []).map((it) => [`${it.court_office_code} ${it.case_no}`, it]));
  return {
    ...auction,
    rounds: rounds.map(({ photos, detail, ...round }) => ({
      ...round,
      detail: {
        photos,
        ...detail,
        ...casesAt.get(`${round.court_office_code} ${round.case_no}`),
        ...itemsAt.get(`${round.court_office_code} ${itemOf(round)}`),
      },
    })),
  };
}

/** `receivedOn`: the day the court's list was last received whole; undefined when no day is known. */
export type CourtAuction = ReturnType<typeof joinBlocks> & { receivedOn?: string };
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
  const document = await parcelLaneDocument("court-auction", ReadSchema, pnu, signal);
  if (document === null) return null;
  return {
    ...unsettled(joinBlocks(document.court_auction)),
    receivedOn: document.through.court_auction_item,
  };
}
