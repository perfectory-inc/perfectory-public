import type { ParcelFact } from "../../fact";
import text from "./ko.json";
import { fetchRealTransaction, type RealTransaction } from "./real-transaction";

/** The parcel's own deals, and its 법정동's 공장·창고 deals when the document carries them. */
export const realTransaction: ParcelFact<RealTransaction | null> = {
  id: "realTransaction",
  text,
  query: (pnu) => ({
    queryKey: ["panel", "parcel", "real-transaction", pnu],
    queryFn: ({ signal }) => fetchRealTransaction(pnu, signal),
    // The lane's Gold is rebuilt once a day.
    staleTime: 60 * 60_000,
  }),
};
