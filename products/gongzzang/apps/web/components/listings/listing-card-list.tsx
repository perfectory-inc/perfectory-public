"use client";
import { Skeleton } from "@gongzzang/ui";
import { useTranslations } from "next-intl";
import { useEffect, useRef } from "react";
import { ListingCard } from "@/components/listings/listing-card";
import { LoadFailed } from "@/components/load-failed";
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

  if (query.isLoading) {
    return (
      <div className="flex flex-col gap-4 p-5">
        {SKELETON_KEYS.map((k) => (
          <Skeleton key={k} className="h-72 w-full" />
        ))}
      </div>
    );
  }

  if (query.isLoadingError) {
    return (
      <div className="p-5">
        <LoadFailed what={t("errors.fetchFailed")} error={query.error} retry={query.refetch} />
      </div>
    );
  }

  const allListings = query.data?.pages.flatMap((p) => p.listings) ?? [];

  if (allListings.length === 0) {
    return (
      <div className="p-8 text-center text-[length:var(--text-body-sm)] text-[var(--color-muted)]">
        {t("empty")}
      </div>
    );
  }

  return (
    <div className="flex flex-col gap-4 p-5">
      {allListings.map((listing) => (
        <ListingCard key={listing.listing_id} data={listing} />
      ))}
      <div ref={sentinelRef} className="h-8" />
      {query.isFetchingNextPage && (
        <div className="text-center text-[length:var(--text-caption)] text-[var(--color-muted)]">
          {t("loading")}
        </div>
      )}
      {query.isFetchNextPageError && (
        <LoadFailed what={t("errors.moreFailed")} error={query.error} retry={query.fetchNextPage} />
      )}
    </div>
  );
}
