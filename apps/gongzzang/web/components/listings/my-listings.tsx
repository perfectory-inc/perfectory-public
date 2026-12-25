"use client";

/**
 * 내 매물: a member's listings by where they stand (in the order a member acts on them), each with its edit, its next
 * step and the reason of a rejection not yet left behind. The office tab reads the listings of
 * the offices the member holds a place in and the businesses they represent; the platform's rules decide what they may do with each.
 */

import { Button, LoadFailed, QueryState } from "@gongzzang/ui";
import { useInfiniteQuery } from "@tanstack/react-query";
import type { Route } from "next";
import Link from "next/link";
import { useTranslations } from "next-intl";
import { useState } from "react";

import { PlaceName } from "@/components/listings/facilities-fold";
import {
  ListingActions,
  type Standing,
  StandingNotes,
  standingOf,
} from "@/components/listings/listing-actions";
import {
  fetchMyListings,
  type MyListing,
  type MyListingsScope,
  myListingsKey,
} from "@/lib/listings/mutations";
import { useOfferedBadges } from "@/lib/listings/offered";
import { descriptionText, kindOf } from "@/lib/listings/platform";
import { useListingPrice } from "@/lib/listings/price";
import { ROUTES } from "@/lib/routes";

const ORDER: readonly Standing[] = [
  "draft",
  "rejected",
  "in_review",
  "published",
  "paused",
  "closed",
];
const SCOPES: readonly MyListingsScope[] = ["own", "office"];

/** Whether its seller is still to say what it offers: a factory or a warehouse imported from before the question. */
const scopeUnsaid = ({ listing, state }: MyListing) =>
  !listing.scope && listing.category !== "land" && standingOf(state) !== "closed";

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

/** One listing: what is offered of which address for how much, so a member tells one of theirs from another. */
function Mine({ of }: { of: MyListing }): React.ReactElement {
  const { listing, state } = of;
  const t = useTranslations("listingForm.myListings");
  const tValue = useTranslations("listings.values");
  const price = useListingPrice();
  const offered = useOfferedBadges(listing, true);
  const [first] = listing.parcels;
  const text = descriptionText(listing.description);
  return (
    <li className="space-y-2 rounded-md border border-hairline px-4 py-3">
      <p className="text-sm font-medium text-ink">
        {[
          tValue(kindOf(listing)),
          tValue(`DealType.${listing.deal_type}`),
          ...offered,
          price(listing),
        ].join(" · ")}
      </p>
      {first ? <PlaceName pnu={first.pnu} /> : null}
      {text ? <p className="line-clamp-1 text-sm text-muted">{text}</p> : null}
      <StandingNotes state={state} />
      {scopeUnsaid(of) ? (
        <p className="text-sm text-ink">{t(`scopeUnsaid.${listing.deal_type}`)}</p>
      ) : null}
      <div className="flex gap-2">
        {/* One a report took down does not come back. */}
        {state.closed_reason !== "reported" && (
          <Button asChild variant="ghost" size="sm">
            <Link href={ROUTES.listings.edit(listing.listing_id) as Route}>{t("edit")}</Link>
          </Button>
        )}
        <ListingActions of={of} />
      </div>
    </li>
  );
}

function ScopeList({ scope }: { scope: MyListingsScope }): React.ReactElement {
  const t = useTranslations("listingForm.myListings");
  const tStatus = useTranslations("listingForm.editPage.statusValues");
  const tError = useTranslations("listings.errors");
  const mine = useInfiniteQuery({
    queryKey: myListingsKey(scope),
    queryFn: ({ pageParam }) => fetchMyListings(scope, pageParam),
    initialPageParam: null as string | null,
    getNextPageParam: (page) => page.next_page_token,
  });

  return (
    <QueryState
      read={mine}
      failed={t("loadError")}
      empty={t(`empty.${scope}`)}
      isEmpty={({ pages }) => pages.every((page) => page.items.length === 0)}
    >
      {({ pages }) => (
        <div className="space-y-8">
          {ORDER.map((status) => {
            const rows = pages
              .flatMap((page) => page.items)
              .filter(({ state }) => standingOf(state) === status);
            if (rows.length === 0) return null;
            return (
              <section key={status} aria-labelledby={`mine-${scope}-${status}`}>
                <h2
                  id={`mine-${scope}-${status}`}
                  className="mb-3 text-base font-semibold text-ink"
                >
                  {t("section", { status: tStatus(status), count: rows.length })}
                </h2>
                <ul className="space-y-3">
                  {rows.map((row) => (
                    <Mine key={row.listing.listing_id} of={row} />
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
      )}
    </QueryState>
  );
}
