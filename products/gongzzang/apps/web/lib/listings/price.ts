import { useTranslations } from "next-intl";
import { formatPriceKrw } from "@/lib/listings/format";
import type { Listing } from "@/lib/listings/platform";

/** A listing's price: a sale's, or a lease's deposit and rent. An unset one is 0 (the contract's serde default). */
export function useListingPrice(): (listing: Listing) => string {
  const t = useTranslations("listings.card");
  return (listing) =>
    listing.deal_type === "sale"
      ? formatPriceKrw(listing.sale_price_krw ?? 0)
      : t("leasePrice", {
          deposit: formatPriceKrw(listing.deposit_krw ?? 0),
          rent: formatPriceKrw(listing.monthly_rent_krw ?? 0),
        });
}
