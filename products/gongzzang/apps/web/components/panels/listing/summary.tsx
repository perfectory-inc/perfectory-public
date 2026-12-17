"use client";
import { Badge } from "@gongzzang/ui";
import { MEDIA_QUERIES_MAX } from "@gongzzang/ui/tokens.js";
import { useTranslations } from "next-intl";
import { PhotoTile } from "@/components/media/photo-grid";
import { parcelMediaStore } from "@/lib/api/public-auction";
import { formatPriceKrw } from "@/lib/listings/format";
import { descriptionText, type Listing } from "@/lib/listings/platform";
import { storedPhoto } from "@/lib/media/photo-src";
import type { PanelStackEntry } from "@/lib/panel/types";

/** The cover fills the panel: the whole width of a phone, 600px on a desktop panel. */
const COVER_SIZES = `${MEDIA_QUERIES_MAX.xl} 100vw, 600px`;

/** The platform's listing (root ADR-0658): its first photo from the shared media store (root ADR-0634), kind, deal, price, PNU, description, tags. */
export function ListingSummaryCard({
  data,
}: {
  entry: Extract<PanelStackEntry, { kind: "listing" }>;
  data: Listing | null;
}) {
  const t = useTranslations("panels.listing.summary");
  const tListings = useTranslations("listings");
  // The panel renders "empty" for a null listing before it reaches here.
  if (!data) return null;
  const kind = data.category
    ? tListings(`values.Category.${data.category}`)
    : tListings(`values.AssetType.${data.asset_type}`);
  const price =
    data.deal_type === "sale"
      ? formatPriceKrw(data.sale_price_krw ?? 0)
      : tListings("card.leasePrice", {
          deposit: formatPriceKrw(data.deposit_krw ?? 0),
          rent: formatPriceKrw(data.monthly_rent_krw ?? 0),
        });
  const cover = storedPhoto(data.photos?.[0] ?? "");
  const tags = data.tags ?? [];

  return (
    <div className="flex flex-col gap-4 p-6">
      {cover && (
        <div className="relative aspect-[4/3] w-full overflow-hidden rounded-md bg-[var(--color-surface-cream-strong)]">
          <PhotoTile
            store={parcelMediaStore()}
            photo={cover}
            alt={kind}
            viewOriginal={t("viewOriginal")}
            sizes={COVER_SIZES}
          />
        </div>
      )}
      <header className="flex items-center gap-2">
        <Badge>{kind}</Badge>
        <Badge variant="outline">{tListings(`values.DealType.${data.deal_type}`)}</Badge>
        {data.price_negotiable && <Badge variant="outline">{tListings("card.negotiable")}</Badge>}
      </header>
      <dl className="grid grid-cols-2 gap-y-2 text-[length:var(--text-body-sm)]">
        <dt className="text-[var(--color-muted)]">{t("price")}</dt>
        <dd>{price}</dd>
        <dt className="text-[var(--color-muted)]">PNU</dt>
        <dd className="font-mono">{data.primary_pnu}</dd>
      </dl>
      <p className="whitespace-pre-wrap text-[length:var(--text-body-sm)] text-[var(--color-muted)]">
        {descriptionText(data.description)}
      </p>
      {tags.length > 0 && (
        <div className="flex flex-wrap gap-1 text-[length:var(--text-caption)] text-[var(--color-muted)]">
          {tags.map((tag) => (
            <span key={tag}>#{tag}</span>
          ))}
        </div>
      )}
    </div>
  );
}
