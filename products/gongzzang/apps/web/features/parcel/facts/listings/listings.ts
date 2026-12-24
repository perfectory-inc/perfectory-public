import { fetchListingPage } from "@/lib/listings/platform";

/** The published listings whose representative asset is on the parcel `pnu` (the list's primary_pnu filter). */
export function fetchParcelListings(pnu: string, signal?: AbortSignal) {
  return fetchListingPage({ primary_pnu: pnu }, undefined, signal);
}
