"use client";

/**
 * 내 매물: a member's listings by status (the platform's five, in the order a member acts on them), each with its
 * edit, its next transition and the reason of a rejection not yet left behind. The office tab reads the listings of
 * the offices the member holds a place in and the businesses they represent; the platform's rules decide what they may do with each.
 */

import { Button } from "@gongzzang/ui";
import { useInfiniteQuery } from "@tanstack/react-query";
import type { Route } from "next";
import Link from "next/link";
import { useTranslations } from "next-intl";
import { useState } from "react";

import { ListingActions, ListingStatus } from "@/components/listings/listing-actions";
import { LoadFailed } from "@/components/load-failed";
import { fetchMyListings, type MyListingsScope, myListingsKey } from "@/lib/listings/mutations";
import { descriptionText, type Listing } from "@/lib/listings/platform";
import { ROUTES } from "@/lib/routes";

const ORDER: readonly Listing["status"][] = [
  "draft",
  "rejected",
  "in_review",
  "published",
  "paused",
  "closed",
];
const SCOPES: readonly MyListingsScope[] = ["own", "office"];

export function MyListings(): React.ReactElement {
  const t = useTranslations("listingForm.myListings");
  const [scope, setScope] = useState<MyListingsScope>("own");
  return (
    <div className="space-y-6">
      <div role="tablist" aria-label={t("tabsLabel")} className="flex gap-2">
        {SCOPES.map((each) => (
          <Button
            key={each}
            type="button"
            role="tab"
            aria-selected={scope === each}
            variant={scope === each ? "primary" : "ghost"}
            size="sm"
            onClick={() => setScope(each)}
          >
            {t(`tabs.${each}`)}
          </Button>
        ))}
      </div>
      <div role="tabpanel">
        <ScopeList key={scope} scope={scope} />
      </div>
    </div>
  );
}

function ScopeList({ scope }: { scope: MyListingsScope }): React.ReactElement {
  const t = useTranslations("listingForm.myListings");
  const tStatus = useTranslations("listingForm.editPage.statusValues");
  const tValue = useTranslations("listings.values");
  const tError = useTranslations("listings.errors");
  const mine = useInfiniteQuery({
    queryKey: myListingsKey(scope),
    queryFn: ({ pageParam }) => fetchMyListings(scope, pageParam),
    initialPageParam: null as string | null,
    getNextPageParam: (page) => page.next_cursor,
  });

  if (mine.isPending) return <p className="text-sm text-[var(--color-muted)]">{t("loading")}</p>;
  if (mine.isLoadingError) {
    return <LoadFailed what={t("loadError")} error={mine.error} retry={mine.refetch} />;
  }
  const all = mine.data.pages.flatMap((page) => page.listings);
  if (all.length === 0) {
    return <p className="text-sm text-[var(--color-muted)]">{t(`empty.${scope}`)}</p>;
  }
  return (
    <div className="space-y-8">
      {ORDER.map((status) => {
        const rows = all.filter((row) => row.listing.status === status);
        if (rows.length === 0) return null;
        return (
          <section key={status} aria-labelledby={`mine-${scope}-${status}`}>
            <h2
              id={`mine-${scope}-${status}`}
              className="mb-3 text-base font-semibold text-[var(--color-ink)]"
            >
              {t("section", { status: tStatus(status), count: rows.length })}
            </h2>
            <ul className="space-y-3">
              {rows.map(({ listing, rejection_reason }) => (
                <li
                  key={listing.listing_id}
                  className="space-y-2 rounded-md border border-[var(--color-hairline)] px-4 py-3"
                >
                  <p className="text-sm font-medium text-[var(--color-ink)]">
                    {listing.category
                      ? tValue(`Category.${listing.category}`)
                      : tValue(`AssetType.${listing.asset_type}`)}{" "}
                    · {tValue(`DealType.${listing.deal_type}`)}
                  </p>
                  {descriptionText(listing.description) ? (
                    <p className="line-clamp-1 text-sm text-[var(--color-muted)]">
                      {descriptionText(listing.description)}
                    </p>
                  ) : null}
                  <ListingStatus listing={listing} rejectionReason={rejection_reason} />
                  <div className="flex gap-2">
                    <Button asChild variant="ghost" size="sm">
                      <Link href={ROUTES.listings.edit(listing.listing_id) as Route}>
                        {t("edit")}
                      </Link>
                    </Button>
                    <ListingActions listing={listing} />
                  </div>
                </li>
              ))}
            </ul>
          </section>
        );
      })}
      {mine.isFetchNextPageError ? (
        <LoadFailed what={tError("moreFailed")} error={mine.error} retry={mine.fetchNextPage} />
      ) : mine.hasNextPage ? (
        <Button
          type="button"
          variant="secondary"
          size="sm"
          disabled={mine.isFetchingNextPage}
          onClick={() => void mine.fetchNextPage()}
        >
          {mine.isFetchingNextPage ? t("loadingMore") : t("more")}
        </Button>
      ) : null}
    </div>
  );
}
