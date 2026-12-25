/** @jsxImportSource @perfectory/ui */
"use client";

import { MAP_LAYER_COLORS } from "@gongzzang/ui/tokens/map";
import { Checkbox, MapButton, MapButtons, Popover, Stack, Text, toast } from "@perfectory/ui";
import { useTranslations } from "next-intl";
import { useEffect, useState } from "react";
import {
  foundationVectorFillLayerId,
  foundationVectorUnitLayerIds,
} from "@/lib/map/foundation-vector-fill-layers";
import type { DrawnMap } from "@/lib/map/use-listing-map";
import {
  ZONING_FAMILIES,
  type ZoningFamilyKey,
  zoningFamilyPending,
  zoningLayerFilter,
  zoningPendingLayers,
} from "@/lib/map/zoning-families";
import { Swatch, Tools, WideOnly } from "@/parts/ground";
import { FOCUS_ZOOM, useMapStore } from "@/stores/map";

/** 지도가 그릴 것이 있는 구역들. */
const DRAWN = ZONING_FAMILIES.filter(({ key }) => zoningFamilyPending(key) !== "all");

/** 지도 오른쪽의 단추: 구역 겹쳐 보기, 평과 ㎡, 내 위치, 가까이와 멀리. */
export function MapTools({ map, mapbox }: DrawnMap): React.ReactElement {
  const t = useTranslations("find.map");
  const pyeong = useMapStore((state) => state.pyeong);
  const near = (by: number) => map.setZoom(map.getZoom() + by, true);
  return (
    <>
      <Tools at="top">
        <MapButtons label={t("look")}>
          {mapbox.getLayer?.(foundationVectorFillLayerId("zoning")) ? (
            <Zones mapbox={mapbox} />
          ) : null}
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

/** 처음에는 모두 꺼져 있어요. 켜면 층의 거르기만 넓혀요: 층은 늘 있어서 필지 판이 읽을 타일이 계속 와요. */
function Zones({ mapbox }: Pick<DrawnMap, "mapbox">) {
  const t = useTranslations("find.map");
  const words = useTranslations("map.zoning");
  const [on, setOn] = useState<ReadonlySet<ZoningFamilyKey>>(() => new Set());
  useEffect(() => {
    const filter = zoningLayerFilter(on);
    for (const layer of foundationVectorUnitLayerIds(mapbox, "zoning")) {
      mapbox.setFilter?.(layer, filter);
    }
  }, [mapbox, on]);
  const turn = (key: ZoningFamilyKey, checked: boolean) =>
    setOn((before) => {
      const next = new Set(before);
      if (checked) next.add(key);
      else next.delete(key);
      return next;
    });
  return (
    <Popover
      title={t("zones")}
      placement="left top"
      trigger={
        <MapButton opens icon="layers" text={t("zone")} label={t("zonesOpen")} on={on.size > 0} />
      }
    >
      <Stack gap="16">
        {DRAWN.map(({ key }) => {
          const missing = on.has(key) ? zoningPendingLayers(key) : [];
          const layers = missing.map((code) => words(`pendingLayers.${code}`)).join("·");
          return (
            <Stack key={key} row between gap="12" align="center">
              <Checkbox
                label={words(`families.${key}`)}
                checked={on.has(key)}
                onChange={(checked) => turn(key, checked)}
                {...(layers && { help: words("notYet", { layers }) })}
              />
              <Swatch color={MAP_LAYER_COLORS.zoning[key]} />
            </Stack>
          );
        })}
        <Text as="p" typography="caption" color="tertiary">
          {t("linesNear")}
        </Text>
      </Stack>
    </Popover>
  );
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
