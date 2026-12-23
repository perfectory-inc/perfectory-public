import { z } from "zod";
import { env } from "@/lib/env";
import { type MediaStore, mediaFileSrc, type StoredFile } from "@/lib/media/photo-src";
import { PnuSchema } from "./building-edge";
import { parcelLaneDocument } from "./edge-document";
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
const PublicAuctionPhotoSchema = GeneratedRound.shape.photos.unwrap().unwrap().element;

export type PublicAuctionPhoto = z.infer<typeof PublicAuctionPhotoSchema>;

export const PublicAuctionDocumentSchema = Generated.extend({
  pnu: PnuSchema,
  public_auction: Generated.shape.public_auction.extend({
    rounds: z.array(
      GeneratedRound.extend({
        photos: GeneratedRound.shape.photos.transform((photos) => photos ?? []),
      }),
    ),
  }),
});

/**
 * The catalog edge serves each onbid media object content-addressed by its sha256,
 * off the same host the by-PNU documents come from; a photo's display sizes are made from it at the
 * edge when it is viewed. 경매 photos are stored in the same store.
 */
export function parcelMediaStore(): MediaStore {
  return { base: env.NEXT_PUBLIC_PARCEL_EDGE_BASE_URL, prefix: "media" };
}

/** The public URL of a photo, map, appraisal report or announcement attachment. */
export function onbidMediaSrc(photo: StoredFile): string {
  return mediaFileSrc(parcelMediaStore(), photo);
}

type PublicAuction = z.infer<typeof PublicAuctionDocumentSchema>["public_auction"];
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

/** The rounds still taking bids: the Gold is built once a day, so a round whose bidding ended since is dropped here. */
export function biddable(auction: PublicAuction, now: Date = new Date()): PublicAuction {
  return {
    ...auction,
    rounds: auction.rounds.filter((round) => Date.parse(round.bid_ends_at) > now.getTime()),
  };
}

/** A parcel with no on-bid public auction is not served: 404 is "none", not a failure. */
export async function fetchPublicAuction(
  pnu: string,
  signal?: AbortSignal,
): Promise<PublicAuctionRound[]> {
  const document = await parcelLaneDocument(
    "public-auction",
    PublicAuctionDocumentSchema,
    pnu,
    signal,
  );
  if (document === null) return [];
  return joinBlocks(biddable(document.public_auction));
}
