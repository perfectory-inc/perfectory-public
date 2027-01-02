import type { ParcelFact } from "../../fact";
import text from "./ko.json";
import { fetchPublicAuction, type PublicAuctions } from "./public-auction";

export const publicAuction: ParcelFact<PublicAuctions, "publicAuction"> = {
  id: "publicAuction",
  text,
  query: (pnu) => ({
    queryKey: ["panel", "parcel", "public-auction", pnu],
    queryFn: ({ signal }) => fetchPublicAuction(pnu, signal),
    staleTime: 60_000,
  }),
};
