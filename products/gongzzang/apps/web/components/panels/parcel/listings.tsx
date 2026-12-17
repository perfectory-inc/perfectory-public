// apps/web/components/panels/parcel/listings.tsx
"use client";
import { useTranslations } from "next-intl";
import { ListingCard } from "@/components/listings/listing-card";
import type { ListingPage } from "@/lib/listings/platform";
import type { PanelStackEntry } from "@/lib/panel/types";

/** The parcel's published listings (its first page): a card each, which opens the listing's panel. */
export function ParcelListingsCard({
  data,
}: {
  entry: Extract<PanelStackEntry, { kind: "parcel" }>;
  data: ListingPage;
}) {
  const t = useTranslations("panels.parcel.listings");
  if (data.listings.length === 0) {
    return <div className="p-6 text-center text-[var(--color-muted)]">{t("none")}</div>;
  }
  return (
    <div className="flex flex-col gap-3 p-6">
      <header>
        <h2 className="text-[length:var(--text-title-md)] font-semibold">
          {t("title", { count: data.number_matched })}
        </h2>
      </header>
      <ul className="flex flex-col gap-2">
        {data.listings.map((listing) => (
          <li key={listing.listing_id}>
            <ListingCard data={listing} />
          </li>
        ))}
      </ul>
    </div>
  );
}
