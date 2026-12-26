import type { ParcelFact } from "../../fact";
import { type CourtAuction, fetchCourtAuction } from "./court-auction";
import text from "./ko.json";

export const courtAuction: ParcelFact<CourtAuction | null, "courtAuction"> = {
  id: "courtAuction",
  text,
  query: (pnu) => ({
    queryKey: ["panel", "parcel", "court-auction", pnu],
    queryFn: ({ signal }) => fetchCourtAuction(pnu, signal),
    staleTime: 60_000,
  }),
};
