/** @jsxImportSource @perfectory/ui */
"use client";

import { Button } from "@perfectory/ui";
import { useEffect, useMemo } from "react";
import {
  DEAL_KINDS,
  type DealSpot,
  type DealWords,
  parcelSpots,
  regionSpots,
  unplacedKinds,
} from "@/lib/deals/on-map";
import { useDealsOnMap } from "@/lib/deals/use-deals-on-map";
import findDealsWords from "@/lib/i18n/messages/find-deals.ko.json";
import findLayersWords from "@/lib/i18n/messages/find-layers.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { coversOf } from "@/lib/map/bring-to-sight";
import { dealLetters } from "@/lib/map/deal-images";
import {
  coverDeals,
  type DealLevel,
  DONG_ZOOM,
  dealAt,
  drawDeals,
  fillDeals,
  levelAt,
  PARCEL_ZOOM,
  type PressedDeal,
  squaresIn,
  whenStill,
} from "@/lib/map/deal-prices";
import type { MapboxGLLike } from "@/lib/map/listing-map-runtime";
import type { DrawnMap } from "@/lib/map/use-listing-map";
import { usePanelStack } from "@/lib/panel/use-panel-stack";
import { useMapStore } from "@/stores/map";

const useTranslations = translationsFrom(findDealsWords, findLayersWords);

type Bridge = MapboxGLLike & {
  readonly getZoom: () => number;
  readonly getBounds: () => Record<"getWest" | "getSouth" | "getEast" | "getNorth", () => number>;
  readonly on: (event: string, handler: (e: { point?: unknown }) => void) => void;
  readonly off: (event: string, handler: (e: { point?: unknown }) => void) => void;
};

/** 지도가 멈출 때마다 어디까지 보이는지 적어요: 가까이서만 땅마다의 거래를 물어요. */
function useSeen(mapbox: MapboxGLLike) {
  useEffect(() => {
    const map = mapbox as Bridge;
    const settled = () => {
      const level = levelAt(map.getZoom());
      const box = map.getBounds();
      const squares =
        level === "parcel"
          ? squaresIn(box.getWest(), box.getSouth(), box.getEast(), box.getNorth())
          : [];
      const before = useMapStore.getState().dealsSeen;
      if (before?.level === level && String(before.squares) === String(squares)) return;
      useMapStore.setState({ dealsSeen: { level, squares } });
    };
    const unhear = whenStill(mapbox, settled);
    settled();
    return () => {
      unhear();
      useMapStore.setState({ dealsSeen: null });
    };
  }, [mapbox]);
}

/** `say`, asked only the first time for each. */
function once<T>(say: (of: T) => string): (of: T) => string {
  const said = new Map<T, string>();
  return (of) => {
    const known = said.get(of) ?? say(of);
    said.set(of, known);
    return known;
  };
}

function useWords(): DealWords {
  const t = useTranslations("find.layers");
  const kind = useTranslations("find.townDeals.kinds");
  const guessed = useTranslations("find")("inferred");
  return useMemo(
    () => ({
      // Looked up once: thousands of deals are worded with the same few words.
      kind: once(kind),
      sold: once((sold) => (sold === "whole" ? "" : t(`sold.${sold}`))),
      count: once((count) => t("count", { count })),
      zone: once((zone) => t(`zoned.${zone}`)),
      land: t("land"),
      perArea: t("per.area"),
      lastYear: t("lastYear"),
      guessed,
    }),
    [t, kind, guessed],
  );
}

/** 값에 쓰는 모든 글자. 동네와 용도지역의 이름은 빼고. */
const lettersOf = ({ kind, sold, count, zone: _, ...rest }: DealWords) =>
  [
    ...DEAL_KINDS.map(kind),
    ...(["whole", "unit", "share", "unknown"] as const).map(sold),
    count(1234567890),
    ...Object.values(rest),
  ].join(" ");

/** 지도에 겹친 실거래 값. 켜져 있는 동안만 있어요. */
export default function DealLayer({ map, mapbox }: DrawnMap): React.ReactElement {
  const deals = useMapStore((state) => state.layers.deals);
  const words = useWords();
  const { stack, open } = usePanelStack();
  useSeen(mapbox);
  const { level, regions, cells } = useDealsOnMap();
  useEffect(() => drawDeals(mapbox), [mapbox]);
  // biome-ignore lint/correctness/useExhaustiveDependencies: 판과 칩이 바뀌면 가리는 자리도 바뀐다.
  useEffect(() => {
    const cover = () => coverDeals(mapbox, coversOf(map.getElement()));
    // 지도가 움직이는 동안에는 가리는 자리도 지도와 함께 밀려 가므로 치워 둔다.
    const uncover = () => coverDeals(mapbox, []);
    cover();
    return whenStill(mapbox, cover, uncover);
  }, [map, mapbox, stack, deals]);

  const far = useMemo(() => regionSpots(regions, words), [regions, words]);
  const names = useMemo(
    () =>
      regions
        .flatMap((answer) => answer.regions)
        .map(({ name, zone }) => name + (zone ? words.zone(zone) : ""))
        .join(""),
    [regions, words],
  );
  const said = lettersOf(words);
  useWritten(mapbox, level, far, said + names);
  const near = useMemo(
    () => parcelSpots(cells, deals, words, new Date().getFullYear()),
    [cells, deals, words],
  );
  useWritten(mapbox, "parcel", near, said);

  useEffect(() => {
    const closer = ([lon, lat]: PressedDeal["at"], zoom: number) => {
      const more = Math.max(1, Math.ceil(zoom - (mapbox as Bridge).getZoom()));
      map.morph(new naver.maps.LatLng(lat, lon), map.getZoom() + more);
    };
    const go = ({ level, id, at }: PressedDeal) => {
      const { picking } = useMapStore.getState();
      if (level === "parcel" && picking) picking.onPick(id);
      else if (level === "parcel") open({ kind: "parcel", id, view: "summary" });
      else if (level === "sigungu") closer(at, DONG_ZOOM);
      else {
        useMapStore.setState({ pressed: { id, at: { lon: at[0], lat: at[1] } } });
        open({ kind: "town", id, view: "summary" });
      }
    };
    const pressed = ({ point }: { point?: unknown }) => {
      const hit = dealAt(mapbox, point);
      if (hit) go(hit);
    };
    (mapbox as Bridge).on("click", pressed);
    return () => (mapbox as Bridge).off("click", pressed);
  }, [map, mapbox, open]);
  return <FarOnly map={map} />;
}

/** 가까이 온 지도에 켠 것이 하나도 없는 까닭. 말없이 비면 거래가 없는 곳으로 읽혀요. */
export function FarOnly({ map }: Pick<DrawnMap, "map">): React.ReactElement | null {
  const t = useTranslations("find.layers");
  const kindOf = useTranslations("find.townDeals.kinds");
  const near = useMapStore((state) => state.dealsSeen?.level === "parcel");
  const { kinds } = useMapStore((state) => state.layers.deals);
  const unplaced = unplacedKinds(useDealsOnMap().regions);
  const [only] = kinds;
  if (!near || !only || kinds.length > 1 || !unplaced.includes(only)) return null;
  return (
    <Button
      size="s"
      color="neutral"
      variant="weak"
      onPress={() => map.morph(map.getCenter(), PARCEL_ZOOM - 1)}
    >
      {t("farOnly", { kind: kindOf(only) })}
    </Button>
  );
}

/** 글자가 오기를 기다려 적어요: 지도의 그림은 한 번 그리면 그 글자로 남아요. */
function useWritten(
  mapbox: MapboxGLLike,
  level: DealLevel,
  spots: readonly DealSpot[],
  said: string,
) {
  useEffect(() => {
    let gone = false;
    void dealLetters(said).then(() => {
      if (!gone) fillDeals(mapbox, level, spots);
    });
    return () => {
      gone = true;
    };
  }, [mapbox, level, spots, said]);
}
