// apps/web/components/panels/parcel/listings.tsx
"use client";
import { useTranslations } from "next-intl";
import { ListingCard } from "@/components/listings/listing-card";
import { Facts } from "@/components/panels/facts";
import { useOfferedParts } from "@/lib/listings/offered";
import type { Listing, ListingPage } from "@/lib/listings/platform";
import { useListingPrice } from "@/lib/listings/price";
import { isUnit } from "@/lib/listings/schema";
import type { PanelStackEntry } from "@/lib/panel/types";
import { usePanelStack } from "@/lib/panel/use-panel-stack";

/**
 * The parcel's published listings (its first page), each opening its panel: a row for one of units or of a part of a
 * building, by its number, and a card for any other.
 */
export function ParcelListingsCard({
  data,
}: {
  entry: Extract<PanelStackEntry, { kind: "parcel" }>;
  data: ListingPage;
}) {
  const t = useTranslations("panels.parcel.listings");
  if (data.listings.length === 0) {
    return <div className="p-6 text-center text-muted">{t("none")}</div>;
  }
  const partial = ({ assets }: Listing) =>
    (assets ?? []).some((asset) => isUnit(asset) || asset.part);
  const rows = data.listings.filter(partial);
  return (
    <div className="flex flex-col gap-3 p-6">
      <header>
        <h2 className="text-title-md font-semibold">
          {t("title", { count: data.number_matched })}
        </h2>
      </header>
      {rows.length > 0 && <UnitListings listings={rows} />}
      <ul className="flex flex-col gap-2">
        {data.listings
          .filter((listing) => !partial(listing))
          .map((listing) => (
            <li key={listing.listing_id}>
              <ListingCard data={listing} />
            </li>
          ))}
      </ul>
    </div>
  );
}

/** Listings by the unit they offer, in the order of the building: "711호 · 매매 4억 8,000만원", its floor and area. */
function UnitListings({ listings }: { listings: readonly Listing[] }) {
  const t = useTranslations("panels.parcel.listings");
  const tDeal = useTranslations("listings.values.DealType");
  const priceOf = useListingPrice();
  const { push } = usePanelStack();
  const assets = listings.flatMap((listing) => listing.assets);
  const partsOf = useOfferedParts(assets);
  const inOrder = partsOf(assets).flatMap((part) => part.assets);
  const placeOf = (listing: Listing) =>
    inOrder.findIndex((asset) => listing.assets.includes(asset));
  const rows = [...listings]
    .sort((a, b) => placeOf(a) - placeOf(b))
    .map((listing) => ({ listing, of: partsOf(listing.assets) }));
  return (
    <ul aria-label={t("byUnit")} className="divide-y divide-hairline border-hairline border-y">
      {rows.map(({ listing, of }) => {
        const [first, ...others] = of;
        const name = first?.name ?? "";
        return (
          <li key={listing.listing_id}>
            <button
              type="button"
              className="flex w-full flex-col gap-0.5 py-3 text-left hover:bg-surface-soft focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-primary"
              onClick={() => push({ kind: "listing", id: listing.listing_id, view: "summary" })}
            >
              <span className="flex w-full items-baseline justify-between gap-3 text-body-sm">
                <span className="font-medium text-ink">
                  {others.length > 0 ? t("andMore", { name, count: others.length }) : name}
                </span>
                <span className="text-right font-medium text-ink">
                  {tDeal(listing.deal_type)} {priceOf(listing)}
                </span>
              </span>
              {others.length === 0 && first && (
                <span className="text-body-sm text-muted">
                  <Facts of={first.facts} />
                </span>
              )}
            </button>
          </li>
        );
      })}
    </ul>
  );
}
