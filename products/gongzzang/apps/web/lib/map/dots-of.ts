import type { ListingView } from "@/lib/listings/platform";
import type { ListingDot } from "@/lib/map/listing-points";

/** 지도에 놓을 매물들. 자리를 아직 모르는 매물은 빠져요. */
export const dotsOf = (views: readonly ListingView[]): ListingDot[] =>
  views.flatMap(({ listing, point, area }) => {
    const [lon, lat] = point ?? [];
    if (lon === undefined || lat === undefined) return [];
    const { category, deal_type, sale_price_krw, deposit_krw, monthly_rent_krw } = listing;
    const area_m2 = area.main === "land" ? area.land_m2 : area.floor_m2;
    const tag = { category, deal_type, sale_price_krw, deposit_krw, monthly_rent_krw, area_m2 };
    return [{ id: listing.listing_id, at: [lon, lat] as const, tag }];
  });
