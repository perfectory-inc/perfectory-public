"use client";
import { LoadFailed, QueryState, Skeleton } from "@gongzzang/ui";
import { useTranslations } from "next-intl";
import { useEffect, useRef } from "react";
import { ListingCard } from "@/components/listings/listing-card";
import { useListingsQuery } from "@/lib/listings/use-listings-query";

const SKELETON_KEYS = ["sk-0", "sk-1", "sk-2", "sk-3", "sk-4", "sk-5"] as const;

export function ListingCardList() {
  const t = useTranslations("listings");
  const query = useListingsQuery();

  const sentinelRef = useRef<HTMLDivElement>(null);
  useEffect(() => {
    // A page that did not come is asked again by the reader, not by the sentinel still in view.
    if (!sentinelRef.current || query.isFetchNextPageError) return;
    const obs = new IntersectionObserver((entries) => {
      if (entries[0]?.isIntersecting && query.hasNextPage && !query.isFetching) {
        void query.fetchNextPage();
      }
    });
    obs.observe(sentinelRef.current);
    return () => obs.disconnect();
  }, [query]);

  return (
    <QueryState
      read={query}
      failed={t("errors.fetchFailed")}
      empty={t("empty")}
      isEmpty={({ pages }) => pages.every((page) => page.listings.length === 0)}
      loading={
        <div className="flex flex-col gap-4">
          {SKELETON_KEYS.map((k) => (
            <Skeleton key={k} className="h-72 w-full" />
          ))}
        </div>
      }
      className="p-5"
    >
      {({ pages }) => (
        <div className="flex flex-col gap-4 p-5">
          {pages
            .flatMap((page) => page.listings)
            .map((listing) => (
              <ListingCard key={listing.listing_id} data={listing} />
            ))}
          <div ref={sentinelRef} className="h-8" />
          {query.isFetchingNextPage && (
            <div className="text-center text-caption text-muted">{t("loading")}</div>
          )}
          {query.isFetchNextPageError && (
            <LoadFailed
              what={t("errors.moreFailed")}
              error={query.error}
              retry={query.fetchNextPage}
            />
          )}
        </div>
      )}
    </QueryState>
  );
}
