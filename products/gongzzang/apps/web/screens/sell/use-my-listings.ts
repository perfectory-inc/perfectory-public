"use client";

import { useInfiniteQuery } from "@tanstack/react-query";
import { fetchMyListings, type MyListingsScope, myListingsKey } from "@/lib/listings/mutations";

/** 내 매물이나 소속의 매물, 한 쪽씩. */
export const useMyListings = (scope: MyListingsScope, enabled = true) =>
  useInfiniteQuery({
    queryKey: myListingsKey(scope),
    queryFn: ({ pageParam }) => fetchMyListings(scope, pageParam),
    initialPageParam: null as string | null,
    getNextPageParam: (page) => page.next_page_token,
    enabled,
  });
