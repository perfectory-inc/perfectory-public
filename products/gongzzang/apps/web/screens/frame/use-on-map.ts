"use client";

import { useEffect } from "react";
import type { ListingView } from "@/lib/listings/platform";
import { type OnlyOnMap, useMapStore } from "@/stores/map";

/** 매물들의 점. 자리를 아직 모르는 매물은 빠져요. */
export const dotsOf = (views: readonly ListingView[]): OnlyOnMap["listings"] =>
  views.flatMap(({ listing, point }) => {
    const [lon, lat] = point ?? [];
    return lon === undefined || lat === undefined
      ? []
      : [{ id: listing.listing_id, at: [lon, lat] as const }];
  });

/** 이 판이 열려 있는 동안 지도에는 여기 있는 것만 보여요. `onListing`: 점을 누르면 할 일, 없으면 매물의 판이 열려요. */
export function useOnMap(
  shown: Omit<OnlyOnMap, "onListing">,
  onListing?: OnlyOnMap["onListing"],
): void {
  const said = JSON.stringify(shown);
  useEffect(
    () => useMapStore.setState({ kept: { ...JSON.parse(said), onListing } }),
    [said, onListing],
  );
  useEffect(() => () => useMapStore.setState({ kept: null }), []);
}
