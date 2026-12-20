"use client";

/**
 * 내 매물: the caller's own listings by status (the platform's five, in the order a member acts on them), each with
 * its edit, its next transition and, for a rejection, the reviewer's reason.
 */

import { Button } from "@gongzzang/ui";
import { useQuery } from "@tanstack/react-query";
import type { Route } from "next";
import Link from "next/link";
import { useTranslations } from "next-intl";

import { ListingActions, ListingStatus } from "@/components/listings/listing-actions";
import { fetchMyListings, MY_LISTINGS_KEY } from "@/lib/listings/mutations";
import { descriptionText, type Listing } from "@/lib/listings/platform";
import { ROUTES } from "@/lib/routes";

const ORDER: readonly Listing["status"][] = [
  "draft",
  "rejected",
  "in_review",
  "published",
  "closed",
];

export function MyListings(): React.ReactElement {
  const t = useTranslations("listingForm.myListings");
  const tStatus = useTranslations("listingForm.editPage.statusValues");
  const tValue = useTranslations("listings.values");
  const mine = useQuery({ queryKey: MY_LISTINGS_KEY, queryFn: fetchMyListings });

  if (mine.isPending) return <p className="text-sm text-[var(--color-muted)]">{t("loading")}</p>;
  if (mine.isError) return <p className="text-sm text-red-600">{t("loadError")}</p>;
  if (mine.data.listings.length === 0) {
    return <p className="text-sm text-[var(--color-muted)]">{t("empty")}</p>;
  }
  return (
    <div className="space-y-8">
      {ORDER.map((status) => {
        const rows = mine.data.listings.filter((row) => row.listing.status === status);
        if (rows.length === 0) return null;
        return (
          <section key={status} aria-labelledby={`mine-${status}`}>
            <h2
              id={`mine-${status}`}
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
    </div>
  );
}
