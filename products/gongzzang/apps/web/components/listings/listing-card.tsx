"use client";
import { Badge, Card } from "@gongzzang/ui";
import { useTranslations } from "next-intl";
import { formatPriceKrw } from "@/lib/listings/format";
import { descriptionText, type Listing } from "@/lib/listings/platform";

/*
 * ListingCard uses the Gongzzang cream-card surface for scannable listing results: the platform's listing (root
 * ADR-0658) as its kind, deal, price, description and tags. Photos join when the import has carried them to R2
 * (root ADR-0634), the detail panel when it reads the platform's listing.
 */
interface ListingCardProps {
  data: Listing;
}

export function ListingCard({ data }: ListingCardProps) {
  const t = useTranslations("listings");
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

  return (
    <Card surface="cream-card" className="overflow-hidden">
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
  );
}
