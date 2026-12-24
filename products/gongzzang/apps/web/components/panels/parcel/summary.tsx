// apps/web/components/panels/parcel/summary.tsx
"use client";
import type { ParcelFact } from "@/features/parcel/fact";
import {
  parcelCourtAuctionQuery,
  parcelListingsQuery,
  parcelPublicAuctionQuery,
  parcelRealTransactionQuery,
} from "@/features/parcel/queries";
import { type CourtAuction, courtAuctionTotal } from "@/lib/api/court-auction";
import type { PublicAuctionRound } from "@/lib/api/public-auction";
import type { RealTransaction } from "@/lib/api/real-transaction";
import ko from "@/lib/i18n/ko.json";
import type { ListingPage } from "@/lib/listings/platform";
import { ParcelCourtAuctionCard } from "./court-auction";
import { ParcelListingsCard } from "./listings";
import { ParcelPublicAuctionCard } from "./public-auction";
import { ParcelComparablesCard, ParcelRealTransactionsCard } from "./real-transaction";

const words = ko.panels.parcel.summary;

const listings: ParcelFact<ListingPage> = {
  id: "listings",
  text: { name: words.categories.listings },
  query: parcelListingsQuery,
  count: (answer) => answer.number_matched || null,
  sections: (answer) =>
    answer
      ? [
          {
            id: "listings",
            label: words.categories.listings,
            content: <ParcelListingsCard data={answer} />,
          },
        ]
      : [],
};

const publicAuction: ParcelFact<PublicAuctionRound[]> = {
  id: "publicAuction",
  text: { name: words.categories.publicAuction },
  query: parcelPublicAuctionQuery,
  count: (answer) => answer.length || null,
  sections: (answer) =>
    answer
      ? [
          {
            id: "publicAuction",
            label: words.categories.publicAuction,
            content: <ParcelPublicAuctionCard rounds={answer} />,
          },
        ]
      : [],
};

const courtAuction: ParcelFact<CourtAuction | null> = {
  id: "courtAuction",
  text: { name: words.categories.courtAuction },
  query: parcelCourtAuctionQuery,
  count: (answer) => (answer && courtAuctionTotal(answer)) || null,
  sections: (answer) =>
    answer
      ? [
          {
            id: "courtAuction",
            label: words.categories.courtAuction,
            content: <ParcelCourtAuctionCard data={answer} />,
          },
        ]
      : [],
};

/** The parcel's own deals, then its 법정동's 공장·창고 deals when the document carries them. */
const realTransaction: ParcelFact<RealTransaction | null> = {
  id: "realTransaction",
  text: { name: words.categories.realTransaction },
  query: parcelRealTransactionQuery,
  count: (answer) => answer?.transactionTotal ?? null,
  sections(answer) {
    if (!answer) return [];
    const { ownSection, comparablesSection } = ko.panels.parcel.realTransaction;
    const own = {
      id: "realTransactionOwn",
      label: ownSection,
      content: <ParcelRealTransactionsCard data={answer} />,
    };
    if (answer.comparables.length === 0) return [own];
    const content = <ParcelComparablesCard data={answer} />;
    return [own, { id: "realTransactionComparables", label: comparablesSection, content }];
  },
};

/** The facts still here; each moves to a folder of its own under `features/parcel/facts`. */
export const OLD_FACTS = {
  listings,
  publicAuction,
  courtAuction,
  realTransaction,
};
