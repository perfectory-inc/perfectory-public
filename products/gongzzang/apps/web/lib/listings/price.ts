import { formatPrice } from "@perfectory/korean";
import { useTranslations } from "next-intl";
import type { ListingCard } from "@/lib/listings/platform";

type Head = ListingCard["listing"];
type Words = ReturnType<typeof useTranslations<"listings">>;
interface Deal {
  readonly deal_type: Head["deal_type"];
  readonly monthly_rent_krw?: number | null;
}

/** The deal in a word: a lease without a rent is 「전세」. */
const dealWord = (t: Words, { deal_type, monthly_rent_krw }: Deal): string =>
  deal_type === "lease" && monthly_rent_krw === 0
    ? t("card.jeonse")
    : t(`values.DealType.${deal_type}`);

function priceOf(t: Words, listing: Head): string {
  if (listing.deal_type === "sale") return formatPrice(listing.sale_price_krw ?? 0);
  const deposit = formatPrice(listing.deposit_krw ?? 0);
  if (listing.monthly_rent_krw === 0) return deposit;
  return t("card.leasePrice", { deposit, rent: formatPrice(listing.monthly_rent_krw ?? 0) });
}

/** The deal and its price: 「매매 3억」, 「임대 1억 / 월 500만」, 「전세 2억」. An unset price is 0. */
export const dealPrice = (t: Words, listing: Head): string =>
  `${dealWord(t, listing)} ${priceOf(t, listing)}`;

export function useDealWord(): (deal: Deal) => string {
  const t = useTranslations("listings");
  return (deal) => dealWord(t, deal);
}

export function useDealPrice(): (listing: Head) => string {
  const t = useTranslations("listings");
  return (listing) => dealPrice(t, listing);
}
