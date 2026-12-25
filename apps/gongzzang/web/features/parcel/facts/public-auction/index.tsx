"use client";

import type { ParcelFact } from "../../fact";
import { ParcelPublicAuctionCard } from "./card";
import text from "./ko.json";
import { fetchPublicAuction, type PublicAuctionRound } from "./public-auction";

export const publicAuction: ParcelFact<PublicAuctionRound[]> = {
  id: "publicAuction",
  text,
  query: (pnu) => ({
    queryKey: ["panel", "parcel", "public-auction", pnu],
    queryFn: ({ signal }) => fetchPublicAuction(pnu, signal),
    staleTime: 60_000,
  }),
  count: (answer) => answer.length || null,
  sections: (answer) =>
    answer
      ? [
          {
            id: "publicAuction",
            label: text.name,
            content: <ParcelPublicAuctionCard rounds={answer} />,
          },
        ]
      : [],
};
