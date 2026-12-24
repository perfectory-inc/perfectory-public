"use client";

import type { ParcelFact } from "../../fact";
import { ParcelComparablesCard, ParcelRealTransactionsCard } from "./card";
import text from "./ko.json";
import { fetchRealTransaction, type RealTransaction } from "./real-transaction";

/** The parcel's own deals, then its 법정동's 공장·창고 deals when the document carries them. */
export const realTransaction: ParcelFact<RealTransaction | null> = {
  id: "realTransaction",
  text,
  query: (pnu) => ({
    queryKey: ["panel", "parcel", "real-transaction", pnu],
    queryFn: ({ signal }) => fetchRealTransaction(pnu, signal),
    // The lane's Gold is rebuilt once a day.
    staleTime: 60 * 60_000,
  }),
  count: (answer) => answer?.transactionTotal ?? null,
  sections(answer) {
    if (!answer) return [];
    const own = {
      id: "realTransactionOwn",
      label: text.ownSection,
      content: <ParcelRealTransactionsCard data={answer} />,
    };
    if (answer.comparables.length === 0) return [own];
    const content = <ParcelComparablesCard data={answer} />;
    return [own, { id: "realTransactionComparables", label: text.comparablesSection, content }];
  },
};
