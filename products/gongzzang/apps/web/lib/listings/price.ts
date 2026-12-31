import { formatPrice } from "@perfectory/korean";
import { translationsFrom } from "@/lib/i18n/translations";
import type { Listing } from "@/lib/listings/platform";
import { listingWords } from "@/lib/listings/words";

const useTranslations = translationsFrom(listingWords);

/** The deal in a word: a lease without a rent is 「전세」. */
export function useDealWord(): (deal: {
  readonly deal_type: Listing["deal_type"];
  readonly monthly_rent_krw?: number | null;
}) => string {
  const t = useTranslations("listings");
  return ({ deal_type, monthly_rent_krw }) =>
    deal_type === "lease" && monthly_rent_krw === 0
      ? t("card.jeonse")
      : t(`values.DealType.${deal_type}`);
}

/** The deal and its price: 「매매 3억」, 「임대 1억 / 월 500만」, 「전세 2억」. An unset price is 0. */
export function useDealPrice(): (listing: Listing) => string {
  const t = useTranslations("listings.card");
  const dealOf = useDealWord();
  const priceOf = (listing: Listing) => {
    if (listing.deal_type === "sale") return formatPrice(listing.sale_price_krw ?? 0);
    const deposit = formatPrice(listing.deposit_krw ?? 0);
    if (listing.monthly_rent_krw === 0) return deposit;
    return t("leasePrice", { deposit, rent: formatPrice(listing.monthly_rent_krw ?? 0) });
  };
  return (listing) => `${dealOf(listing)} ${priceOf(listing)}`;
}
