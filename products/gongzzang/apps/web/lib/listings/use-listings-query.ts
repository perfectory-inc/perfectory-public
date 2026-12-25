"use client";
import { useInfiniteQuery } from "@tanstack/react-query";
import { toCql2 } from "@/lib/listings/filters";
import { fetchListingPage } from "@/lib/listings/platform";
import { useListingsStore } from "@/stores/listings";

/** The published listings the filter bar keeps, from the platform, a page at a time. */
export function useListingsQuery() {
  const filters = useListingsStore((state) => state.filters);
  return useInfiniteQuery({
    queryKey: ["platform-listings", toCql2(filters) ?? ""],
    queryFn: ({ pageParam, signal }) =>
      fetchListingPage(filters, { page_token: pageParam }, signal),
    initialPageParam: undefined as string | undefined,
    getNextPageParam: (last) => last.next_page_token ?? undefined,
  });
}
