import type { ListingPage } from "@/lib/listings/platform";
import type { ParcelFact } from "../../fact";
import text from "./ko.json";
import { fetchParcelListings } from "./listings";

export const listings: ParcelFact<ListingPage, "listings"> = {
  id: "listings",
  text,
  query: (pnu) => ({
    queryKey: ["panel", "parcel", "listings", pnu],
    queryFn: ({ signal }) => fetchParcelListings(pnu, signal),
    staleTime: 60_000,
  }),
};
