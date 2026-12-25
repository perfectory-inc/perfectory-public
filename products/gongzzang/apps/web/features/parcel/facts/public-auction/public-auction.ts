import { z } from "zod";
import { PnuSchema } from "@/lib/api/building-edge";
import { parcelLaneDocument } from "@/lib/api/edge-document";
import { ParcelPublicAuctionByPnuSchema as Generated } from "./public-auction.generated";

// A parcel's on-bid public auctions are their own by-PNU document on the parcel edge
// (`parcel-public-auction` lane), apart from the parcel document. The panel shows
// the source's own words: a code is shown by the name the provider sends with
// it (`*_nm`), never translated here; a null name is shown as nothing.
// The document's shape is the foundation's schema registry's: the generated schema
// is its current revision narrowed to what this panel reads, accepting every revision of the major
// by subject and major alone, so a revision that adds a field changes nothing here. This file only
// extends it.
// Each auction round carries its onbid media: photos and the appraisal report,
// content-addressed by sha256 on the catalog edge. A round may legitimately carry none, and a
// revision-1 round has no `photos` at all: both read as [].
const GeneratedRound = Generated.shape.public_auction.shape.rounds.element;

export const DocumentSchema = Generated.extend({
  pnu: PnuSchema,
  public_auction: Generated.shape.public_auction.extend({
    rounds: z.array(
      GeneratedRound.extend({
        photos: GeneratedRound.shape.photos.transform((photos) => photos ?? []),
      }),
    ),
  }),
});

type PublicAuction = z.infer<typeof DocumentSchema>["public_auction"];
export type PublicAuctionItem = NonNullable<PublicAuction["items"]>[number];
export type PublicAuctionAnnouncement = NonNullable<PublicAuction["announcements"]>[number];

/**
 * A served round with the facts the document carries once for it: its item's
 * detail, bid information, earlier results and maps, and its announcement round. A revision-1 or -2
 * document carries neither block; the round then shows only its own values.
 */
export type PublicAuctionRound = PublicAuction["rounds"][number] & {
  item?: PublicAuctionItem;
  announcement?: PublicAuctionAnnouncement;
};

/** Each round joined to its item block (by `cltr_mng_no`) and announcement block (by announcement number and round). */
export function joinBlocks(auction: PublicAuction): PublicAuctionRound[] {
  const items = new Map((auction.items ?? []).map((item) => [item.cltr_mng_no, item]));
  const announced = new Map(
    (auction.announcements ?? []).map((a) => [`${a.onbid_pbanc_no}:${a.pbct_no}`, a]),
  );
  return auction.rounds.map((round) => ({
    ...round,
    item: round.cltr_mng_no == null ? undefined : items.get(round.cltr_mng_no),
    announcement: announced.get(`${round.onbid_pbanc_no}:${round.pbct_no}`),
  }));
}

/** `receivedOn`: the day Onbid's list was last received whole; undefined when no day is known. */
export type PublicAuctions = { rounds: PublicAuctionRound[]; receivedOn?: string };

/**
 * The rounds with no result yet: the document keeps a round until Onbid takes it off its list, so one the item's
 * earlier results already tell of is dropped here. One whose bidding ended without a result stays.
 */
export function unsettled(rounds: PublicAuctionRound[]): PublicAuctionRound[] {
  return rounds.filter(({ item, pbct_nsq, bid_ends_at }) => {
    // A later announcement counts its rounds from the first again: only what was opened after the bidding ended is its.
    const told = item?.history?.some(
      (row) =>
        row.pbct_nsq === pbct_nsq && Date.parse(row.opened_at ?? "") >= Date.parse(bid_ends_at),
    );
    return !told;
  });
}

/** A parcel with no on-bid public auction is not served: 404 is "none", not a failure. */
export async function fetchPublicAuction(
  pnu: string,
  signal?: AbortSignal,
): Promise<PublicAuctions> {
  const document = await parcelLaneDocument("public-auction", DocumentSchema, pnu, signal);
  if (document === null) return { rounds: [] };
  return {
    rounds: unsettled(joinBlocks(document.public_auction)),
    receivedOn: document.through.onbid_real_estate_item,
  };
}
