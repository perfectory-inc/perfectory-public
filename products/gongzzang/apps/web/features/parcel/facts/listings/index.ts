import { fetchListingPage, type ListingPage } from "@/lib/listings/platform";
import type { Parcel } from "@/lib/parcels/parcel";
import type { ParcelFact } from "../../fact";
import text from "./ko.json";

export const listings = {
  id: "listings",
  text,
  /** The published listings on it, as many as one page holds. */
  query: ({ pnu }: Pick<Parcel, "pnu">) => ({
    queryKey: ["panel", "parcel", "listings", pnu],
    queryFn: ({ signal }: { signal: AbortSignal }) =>
      fetchListingPage({}, { pnu, page_size: 50 }, signal),
    staleTime: 60_000,
  }),
} satisfies ParcelFact<"listings", ListingPage>;
