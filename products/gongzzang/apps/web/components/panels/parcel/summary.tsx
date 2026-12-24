// apps/web/components/panels/parcel/summary.tsx
"use client";
import type { ParcelFact } from "@/features/parcel/fact";
import { parcelCourtAuctionQuery, parcelRealTransactionQuery } from "@/features/parcel/queries";
import { type CourtAuction, courtAuctionTotal } from "@/lib/api/court-auction";
import type { RealTransaction } from "@/lib/api/real-transaction";
import ko from "@/lib/i18n/ko.json";
import { ParcelCourtAuctionCard } from "./court-auction";
import { ParcelComparablesCard, ParcelRealTransactionsCard } from "./real-transaction";

const words = ko.panels.parcel.summary;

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
  courtAuction,
  realTransaction,
};
