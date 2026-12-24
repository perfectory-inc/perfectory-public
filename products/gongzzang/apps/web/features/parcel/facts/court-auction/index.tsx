"use client";

import type { ParcelFact } from "../../fact";
import { ParcelCourtAuctionCard } from "./card";
import { type CourtAuction, courtAuctionTotal, fetchCourtAuction } from "./court-auction";
import text from "./ko.json";

export const courtAuction: ParcelFact<CourtAuction | null> = {
  id: "courtAuction",
  text,
  query: (pnu) => ({
    queryKey: ["panel", "parcel", "court-auction", pnu],
    queryFn: ({ signal }) => fetchCourtAuction(pnu, signal),
    staleTime: 60_000,
  }),
  count: (answer) => (answer && courtAuctionTotal(answer)) || null,
  sections: (answer) =>
    answer
      ? [
          {
            id: "courtAuction",
            label: text.name,
            content: <ParcelCourtAuctionCard data={answer} />,
          },
        ]
      : [],
};
