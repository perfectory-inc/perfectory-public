import { formatPrice } from "@perfectory/korean";
import { useTranslations } from "next-intl";
import type { Listing } from "@/lib/listings/platform";

/** A listing's price: a sale's, or a lease's deposit and rent. An unset one is 0. */
export function useListingPrice(): (listing: Listing) => string {
  const t = useTranslations("listings.card");
  return (listing) =>
    listing.deal_type === "sale"
      ? formatPrice(listing.sale_price_krw ?? 0)
      : t("leasePrice", {
          deposit: formatPrice(listing.deposit_krw ?? 0),
          rent: formatPrice(listing.monthly_rent_krw ?? 0),
        });
}
