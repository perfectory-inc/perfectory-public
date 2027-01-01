import type { useTranslations } from "next-intl";
import { formatAreaRound } from "@/lib/listings/format";
import { kindOf, type ListingCard } from "@/lib/listings/platform";
import { dealPrice } from "@/lib/listings/price";

/** 주소에서 지번을 뺀 동네. */
export const townOf = (address: string): string => address.replace(/\s(산\s?)?\d[\d-]*$/, "");

/** 좁은 줄에 적는 자리. 동네의 마지막 이름과 지번: 「가상동 12-3」. */
export function lotOf(address: string): string {
  const town = townOf(address);
  return `${town.split(" ").at(-1)}${address.slice(town.length)}`;
}

/** 카드에 적는 동네. 시·도는 빼요: 「안산시 단원구 성곡동」. 시·군·구가 없는 세종은 그대로 적어요. */
export const shortTownOf = (address: string): string =>
  townOf(address).replace(/^\S+\s(?=\S+\s)/, "");

/** 토지와 건물의 넓이, 건물을 지은 해. 토지 매물이면 용도지역. */
export function sizesOf(
  t: ReturnType<typeof useTranslations<"find.card">>,
  { listing, area, building, zone_name }: ListingCard,
  pyeong: boolean,
): string[] {
  const size = (name: "land" | "floor", m2: number | null) =>
    m2 !== null && t(name, { area: formatAreaRound(m2, pyeong) });
  return [
    size("land", area.land_m2),
    size("floor", area.floor_m2),
    listing.category === "land"
      ? zone_name
      : building.built_year !== null && t("built", { year: building.built_year }),
  ].filter((said) => typeof said === "string");
}

/** 매물 하나를 한 줄로: 「공장 매매 12억, 안산시 단원구 성곡동」. */
export const lineOf = (
  t: ReturnType<typeof useTranslations<"listings">>,
  card: ListingCard,
): string =>
  [
    `${t(`values.${kindOf(card)}`)} ${dealPrice(t, card.listing)}`,
    card.address && shortTownOf(card.address),
  ]
    .filter(Boolean)
    .join(", ");
