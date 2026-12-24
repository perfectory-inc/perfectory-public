import { fetchListingPage } from "@/lib/listings/platform";

/** The published listings on the parcel `pnu`, as many as one page holds. */
export function fetchParcelListings(pnu: string, signal?: AbortSignal) {
  return fetchListingPage({}, { pnu, page_size: 50 }, signal);
}
