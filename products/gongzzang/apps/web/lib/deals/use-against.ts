import findDealsWords from "@/lib/i18n/messages/find-deals.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { formatPricePerPyeong } from "@/lib/listings/format";
import type { DealKind, TownDeals } from "@/lib/search/data-api";
import { against, placeOf, type Sold } from "./per-area";

const useTranslations = translationsFrom(findDealsWords);

/** 가운데 값에서 이 안쪽(%)이면 높지도 낮지도 않다. */
const NEAR = 3;

const wayOf = (percent: number | undefined) => {
  if (percent === undefined) return "unsaid";
  if (Math.abs(percent) <= NEAR) return "near";
  return percent > 0 ? "up" : "down";
};

/** 거래 하나가 3.3㎡당 얼마였고, 공장이나 창고면 그해 그 동이나 단지의 가운데 값과 얼마나 다른지 말하는 글. 통째로 판 건물은 건물 넓이로 나눈 값도. */
export function useAgainst(town: Pick<TownDeals, "kind" | "years" | "inside"> | undefined) {
  const t = useTranslations("find.against");
  return (deal: Sold, kind: DealKind): string[] => {
    const found = against(deal, kind, town?.kind === kind ? town : undefined);
    if (!found) return [];
    const { basis, value, byBuilding, percent } = found;
    const price = t("price", {
      place: placeOf(town ?? {}),
      basis,
      price: formatPricePerPyeong(value * 10_000),
      way: wayOf(percent),
      percent: Math.abs(percent ?? 0),
    });
    if (!byBuilding) return [price];
    return [price, t("byBuilding", { price: formatPricePerPyeong(byBuilding * 10_000) })];
  };
}
