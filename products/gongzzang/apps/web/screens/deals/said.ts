"use client";

import { formatPriceKrw, formatPriceShort } from "@perfectory/korean";
import type { DealConditions, DealRequest } from "@perfectory/platform/member";
import { useQueries, useQuery } from "@tanstack/react-query";
import { formatDay } from "@/lib/data/business";
import { areaNamesQuery, shortArea } from "@/lib/data/regions";
import dealsWords from "@/lib/i18n/messages/deals.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { formatAreaRound } from "@/lib/listings/format";
import { fetchNewestListing, type MyListing, newestListingKey } from "@/lib/listings/mutations";
import { listingWords } from "@/lib/listings/words";
import { useMapStore } from "@/stores/map";
import { useBetween } from "../find/between";
import { useShortName } from "../talks/who";

const useTranslations = translationsFrom(dealsWords, listingWords);

/** 이름에 적는 지역의 수. 나머지는 「외 3곳」. */
const NAMED = 2;

export type Row = [string, string];

/** 지역 번호들의 이름. 아직 읽는 중이거나 없어진 지역은 빠져요. */
export function useAreaNames(codes: readonly string[]): (some: readonly string[]) => string[] {
  const { data } = useQuery(areaNamesQuery(codes));
  return (some) => some.flatMap((code) => data?.get(code) ?? []).map(shortArea);
}

/** 찾는 조건을 말로. 의뢰한 회원과, 조건만 받은 사무소가 같이 써요. */
export function useSaidConditions(codes: readonly string[]) {
  const t = useTranslations("deals");
  const words = useTranslations("listings.values.Category");
  const pyeong = useMapStore((state) => state.pyeong);
  const between = useBetween();
  const namesOf = useAreaNames(codes);
  const range = (
    min: number | null | undefined,
    max: number | null | undefined,
    say: (value: number) => string,
  ) => between([min ?? undefined, max ?? undefined], say);
  const area = (value: number) => formatAreaRound(value, pyeong);
  const said = (of: DealConditions) => ({
    regions: namesOf(of.regions ?? []).join(", "),
    kinds: (of.categories ?? []).map((category) => words(category)).join(", "),
    price: range(of.price_min_krw, of.price_max_krw, formatPriceShort),
    land: range(of.land_area_min_m2, of.land_area_max_m2, area),
    building: range(of.building_area_min_m2, of.building_area_max_m2, area),
  });
  return {
    said,
    /** 「부산 중구, 안산시 상록구 외 3곳 · 공장, 창고」. */
    name: (of: DealConditions) => {
      const areas = namesOf(of.regions ?? []);
      const named = areas.slice(0, NAMED).join(", ");
      const where =
        areas.length > NAMED ? t("areasMore", { named, count: areas.length - NAMED }) : named;
      return [where, said(of).kinds].filter(Boolean).join(" · ");
    },
    rows: (of: DealConditions): Row[] => {
      const { regions, kinds, price, land, building } = said(of);
      return (
        [
          [t("row.regions"), regions],
          [t("row.kinds"), kinds],
          [t("row.price"), price],
          [t("row.land"), land],
          [t("row.building"), building],
        ] satisfies Row[]
      ).filter(([, value]) => value);
    },
  };
}

const heldQuery = (id: string) => ({
  queryKey: newestListingKey(id),
  queryFn: () => fetchNewestListing(id),
  staleTime: 60_000,
});

/** 맡긴 내 매물. 의뢰가 매물로 온 것이 아니면 없어요. */
export const useSold = ({ side, listing_id }: DealRequest): MyListing | undefined =>
  useQuery({
    ...heldQuery(listing_id ?? ""),
    enabled: side === "sell" && listing_id !== null,
  }).data ?? undefined;

/** 의뢰의 이름: 「가상시 · 공장, 창고 · 10억~30억」, 「가상동 315 공장 팔기」. */
export function useDealNames(deals: readonly DealRequest[]): (of: DealRequest) => string {
  const t = useTranslations("deals");
  const shortName = useShortName();
  const { name, said } = useSaidConditions(
    deals.flatMap(({ conditions }) => conditions.regions ?? []),
  );
  const ids = deals.flatMap(({ side, listing_id }) =>
    side === "sell" && listing_id ? [listing_id] : [],
  );
  const sold = useQueries({ queries: ids.map(heldQuery) });
  return ({ side, listing_id, conditions }) => {
    if (side === "buy")
      return [name(conditions), said(conditions).price].filter(Boolean).join(" · ");
    const held = listing_id ? sold[ids.indexOf(listing_id)]?.data : null;
    const what = shortName(
      conditions.site ?? { address: held?.address, category: held?.listing.category },
    );
    return what ? t("selling", { what }) : t("sellingMine");
  };
}

/** 의뢰한 내용의 줄들. */
export function useDealRows({ side, purpose, conditions }: DealRequest, note: string | null) {
  const t = useTranslations("deals");
  const { rows } = useSaidConditions(conditions.regions ?? []);
  const { site, leaseback } = conditions;
  const won = (value: number | null | undefined) => (value ? formatPriceKrw(value) : "");
  const own: Row[] =
    side === "buy"
      ? [[t("row.why"), t(`purpose.${purpose}`)], ...rows(conditions)]
      : [
          [t("row.how"), t(`purpose.${purpose}`)],
          [t("row.address"), site?.address ?? ""],
          [t("row.leave"), leaseback?.leave_on ? formatDay(leaseback.leave_on) : ""],
          [t("row.deposit"), won(leaseback?.deposit_krw)],
          [t("row.rent"), won(leaseback?.monthly_rent_krw)],
          [t("row.asked"), won(site?.price_krw)],
        ];
  return [...own, [t("row.note"), note ?? ""] satisfies Row].filter(([, value]) => value);
}
