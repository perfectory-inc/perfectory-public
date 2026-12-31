/** @jsxImportSource @perfectory/ui */
"use client";

import { MapButton, MapButtons, toast } from "@perfectory/ui";
import { useEffect } from "react";
import findMapWords from "@/lib/i18n/messages/find-map.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import {
  foundationVectorFillLayerId,
  foundationVectorUnitLayerIds,
} from "@/lib/map/foundation-vector-fill-layers";
import type { DrawnMap } from "@/lib/map/use-listing-map";
import { zoningLayerFilter } from "@/lib/map/zoning-families";
import { Tools, WideOnly } from "@/parts/ground";
import { FOCUS_ZOOM, useMapStore } from "@/stores/map";
import { Layers } from "./layers";

const useTranslations = translationsFrom(findMapWords);

/** 지도 오른쪽의 단추: 레이어, 평과 ㎡, 내 위치, 가까이와 멀리. */
export function MapTools({ map, mapbox }: DrawnMap): React.ReactElement {
  const t = useTranslations("find.map");
  const pyeong = useMapStore((state) => state.pyeong);
  useZones(mapbox);
  const near = (by: number) => map.setZoom(map.getZoom() + by, true);
  return (
    <>
      <Tools at="top">
        <MapButtons label={t("look")}>
          <Layers zoned={Boolean(mapbox.getLayer?.(foundationVectorFillLayerId("zoning")))} />
          <MapButton
            icon="area"
            text={t(pyeong ? "m2" : "pyeong")}
            label={t(pyeong ? "asM2" : "asPyeong")}
            onPress={() => useMapStore.setState({ pyeong: !pyeong })}
          />
        </MapButtons>
      </Tools>
      <Tools at="bottom">
        <MapButtons label={t("me")}>
          <Me map={map} />
        </MapButtons>
        <WideOnly>
          <MapButtons label={t("zoom")}>
            <MapButton icon="plus" label={t("nearer")} onPress={() => near(1)} />
            <MapButton icon="minus" label={t("farther")} onPress={() => near(-1)} />
          </MapButtons>
        </WideOnly>
      </Tools>
    </>
  );
}

/** 켠 구역만 그려요. 하나도 안 켜면 층을 숨겨서 타일도 받지 않아요. */
function useZones(mapbox: DrawnMap["mapbox"]) {
  const zones = useMapStore((state) => state.layers.zones);
  useEffect(() => {
    const filter = zoningLayerFilter(new Set(zones));
    for (const layer of foundationVectorUnitLayerIds(mapbox, "zoning")) {
      mapbox.setFilter?.(layer, filter);
      mapbox.setLayoutProperty?.(layer, "visibility", zones.length > 0 ? "visible" : "none");
    }
  }, [mapbox, zones]);
}

/** 지금 있는 곳으로 가요. 그 자리는 주소에 적지 않고, 지도에 보이는 네모의 매물만 물어요. */
function Me({ map }: Pick<DrawnMap, "map">) {
  const t = useTranslations("find.map");
  const go = () =>
    navigator.geolocation.getCurrentPosition(
      ({ coords: { latitude: lat, longitude: lon } }) => {
        useMapStore.setState({ me: { lat, lon } });
        map.morph(new naver.maps.LatLng(lat, lon), FOCUS_ZOOM);
      },
      (error) =>
        toast(t(error.code === error.PERMISSION_DENIED ? "meDenied" : "meLost"), { done: false }),
      { timeout: 10_000, maximumAge: 60_000 },
    );
  return <MapButton icon="locate" label={t("me")} onPress={go} />;
}
