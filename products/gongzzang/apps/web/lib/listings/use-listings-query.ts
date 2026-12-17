"use client";
import { useInfiniteQuery } from "@tanstack/react-query";
import { fetchListingPage } from "@/lib/listings/platform";

/**
 * The published listings from the platform (root ADR-0658), a page at a time. The filter bar and the parcel narrowing
 * join when the platform's list takes filters (ADR-0658 slice 5, CQL2).
 */
export function useListingsQuery() {
  return useInfiniteQuery({
    queryKey: ["platform-listings"],
    queryFn: ({ pageParam, signal }) => fetchListingPage(pageParam, signal),
    initialPageParam: undefined as string | undefined,
    getNextPageParam: (last) => last.next ?? undefined,
  });
}
