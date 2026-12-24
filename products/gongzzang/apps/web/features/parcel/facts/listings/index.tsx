"use client";

import type { ListingPage } from "@/lib/listings/platform";
import type { ParcelFact } from "../../fact";
import { ParcelListingsCard } from "./card";
import text from "./ko.json";
import { fetchParcelListings } from "./listings";

export const listings: ParcelFact<ListingPage> = {
  id: "listings",
  text,
  query: (pnu) => ({
    queryKey: ["panel", "parcel", "listings", pnu],
    queryFn: ({ signal }) => fetchParcelListings(pnu, signal),
    staleTime: 60_000,
  }),
  count: (answer) => answer.number_matched || null,
  sections: (answer) =>
    answer
      ? [
          {
            id: "listings",
            label: text.name,
            content: <ParcelListingsCard data={answer} />,
          },
        ]
      : [],
};
