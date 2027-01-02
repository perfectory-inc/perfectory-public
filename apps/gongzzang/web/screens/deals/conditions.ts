import type { DealConditions, DealRequest } from "@perfectory/platform/member";
import { writeFind } from "@/lib/listings/address";
import type { ListingFilters } from "@/lib/listings/filters";
import { ROUTES } from "@/lib/routes";

/** 의뢰의 조건으로 거른 지도. 지역은 지도가 서 있는 자리라 거르지 않아요. */
export function mapOf(of: DealConditions): string {
  const range = (name: string, min?: number | null, max?: number | null): ListingFilters =>
    min == null && max == null ? {} : { [name]: [min ?? undefined, max ?? undefined] };
  const filters: ListingFilters = {
    deal_type: ["sale"],
    ...(of.categories?.length && { category: of.categories }),
    ...range("sale_price_krw", of.price_min_krw, of.price_max_krw),
    ...range("area_m2", of.land_area_min_m2, of.land_area_max_m2),
    ...range("floor_area_m2", of.building_area_min_m2, of.building_area_max_m2),
  };
  return `${ROUTES.listings.index}?${writeFind(new URLSearchParams(), { filters })}`;
}

export const isOpenBuy = ({ side, status }: DealRequest): boolean =>
  side === "buy" && (status === "received" || status === "working");
