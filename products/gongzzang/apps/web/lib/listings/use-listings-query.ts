"use client";
import { useInfiniteQuery } from "@tanstack/react-query";
import { toCql2 } from "@/lib/listings/filters";
import { fetchListingPage } from "@/lib/listings/platform";
import { useListingsStore } from "@/stores/listings";

/** How many listings the filters keep; `undefined` until the platform says. */
export function useListingCount(): number | undefined {
  return useListingsQuery().data?.pages[0]?.number_matched;
}

/** The published listings the filter bar keeps, from the platform, a page at a time. */
export function useListingsQuery() {
  const filters = useListingsStore((state) => state.filters);
  return useInfiniteQuery({
    queryKey: ["platform-listings", toCql2(filters) ?? ""],
    queryFn: ({ pageParam, signal }) => fetchListingPage(filters, pageParam, signal),
    initialPageParam: undefined as string | undefined,
    getNextPageParam: (last) => last.next ?? undefined,
  });
}
