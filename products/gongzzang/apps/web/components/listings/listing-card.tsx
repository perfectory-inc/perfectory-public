"use client";
import { Badge, Card } from "@gongzzang/ui";
import { useTranslations } from "next-intl";
import { PhotoTile } from "@/components/media/photo-grid";
import { parcelMediaStore } from "@/lib/api/public-auction";
import { formatPriceKrw } from "@/lib/listings/format";
import { descriptionText, type Listing } from "@/lib/listings/platform";
import { storedPhoto } from "@/lib/media/photo-src";
import { usePanelStack } from "@/lib/panel/use-panel-stack";

/*
 * ListingCard uses the Gongzzang cream-card surface for scannable listing results: the platform's listing (root
 * ADR-0658) as its first photo (the shared media store, sized at the edge, root ADR-0634), kind, deal, price,
 * description and tags. A click opens the listing's panel.
 */
/** A card fills the list column: the whole width on a phone, about 400px beside the map. */
const CARD_PHOTO_SIZES = "(max-width: 640px) 100vw, 400px";

interface ListingCardProps {
  data: Listing;
}

export function ListingCard({ data }: ListingCardProps) {
  const t = useTranslations("listings");
  const { push } = usePanelStack();
  const kind = data.category
    ? t(`values.Category.${data.category}`)
    : t(`values.AssetType.${data.asset_type}`);
  const price =
    data.deal_type === "sale"
      ? formatPriceKrw(data.sale_price_krw ?? 0)
      : t("card.leasePrice", {
          deposit: formatPriceKrw(data.deposit_krw ?? 0),
          rent: formatPriceKrw(data.monthly_rent_krw ?? 0),
        });
  const text = descriptionText(data.description);
  // The contract leaves an unset price or tag list out: 0 and none (its serde defaults).
  const tags = data.tags ?? [];
  const cover = storedPhoto(data.photos?.[0] ?? "");

  return (
    <button
      type="button"
      onClick={() => push({ kind: "listing", id: data.listing_id, view: "summary" })}
      className="w-full rounded-[inherit] text-left focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--color-primary)]/30"
      data-testid="listing-card"
    >
      <Card surface="cream-card" className="overflow-hidden">
        {cover && (
          <div className="aspect-[4/3] w-full bg-[var(--color-surface-cream-strong)]">
            <PhotoTile
              store={parcelMediaStore()}
              photo={cover}
              alt={kind}
              viewOriginal={t("card.viewOriginal")}
              sizes={CARD_PHOTO_SIZES}
            />
          </div>
        )}
        <div className="flex flex-col gap-2 p-5">
          <div className="flex items-center gap-2">
            <Badge variant="default">{kind}</Badge>
            <Badge variant="outline">{t(`values.DealType.${data.deal_type}`)}</Badge>
            {data.price_negotiable && <Badge variant="outline">{t("card.negotiable")}</Badge>}
          </div>
          <div className="text-[length:var(--text-title-lg)] font-semibold tracking-[var(--tracking-display-sm)] text-[var(--color-ink)]">
            {price}
          </div>
          {text && (
            <p className="line-clamp-2 text-[length:var(--text-body-sm)] text-[var(--color-muted)]">
              {text}
            </p>
          )}
          {tags.length > 0 && (
            <div className="flex flex-wrap gap-1 text-[length:var(--text-caption)] text-[var(--color-muted)]">
              {tags.map((tag) => (
                <span key={tag}>#{tag}</span>
              ))}
            </div>
          )}
        </div>
      </Card>
    </button>
  );
}
