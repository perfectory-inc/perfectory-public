import { type Lost, Read, useReads } from "@perfectory/ui/read";
import { queryOptions } from "@tanstack/react-query";
import { useMemo } from "react";
import {
  type DealKind,
  type DealRegions,
  fetchDealCell,
  fetchDealRegions,
} from "@/lib/search/data-api";
import { useMapStore } from "@/stores/map";

/** 하루에 한 번 바뀌는 자료라, 보는 동안에는 다시 묻지 않는다. */
const STALE = 60 * 60_000;

/** 전국의 시·군·구나 동마다 최근 1년의 실거래 한 가지. */
export const regionsQuery = (kind: DealKind, level: DealRegions["level"]) =>
  queryOptions({
    queryKey: ["map", "deals", "regions", level, kind],
    queryFn: ({ signal }) => fetchDealRegions(kind, level, signal),
    staleTime: STALE,
  });
const cellQuery = (square: string) =>
  queryOptions({
    queryKey: ["map", "deals", "cell", square],
    queryFn: ({ signal }) => fetchDealCell(square, signal),
    staleTime: STALE,
  });

/** 지금까지 온 답들. 못 읽은 것은 `lost` 로 말한다. */
const come = <T>(reads: readonly Read<T>[]): T[] =>
  reads.flatMap((read) =>
    read.match<T[]>({ waiting: () => [], lost: () => [], read: (answer) => [answer] }),
  );
const none = () => undefined;

/** 지도에 보이는 곳의 실거래. 지도와, 켠 것을 말하는 칩과, 레이어 창이 같은 답을 본다. */
export function useDealsOnMap() {
  const kinds = useMapStore((state) => state.layers.deals.kinds);
  const seen = useMapStore((state) => state.dealsSeen);
  const level: DealRegions["level"] = seen?.level === "sigungu" ? "sigungu" : "legal_dong";
  const regions = useReads((seen ? kinds : []).map((kind) => regionsQuery(kind, level)));
  const cells = useReads((kinds.length > 0 ? (seen?.squares ?? []) : []).map(cellQuery));
  return {
    level,
    regions: useMemo(() => come(regions), [regions]),
    cells: useMemo(() => come(cells), [cells]),
    lost: Read.all([...regions, ...cells]).match<Lost | undefined>({
      waiting: none,
      lost: (lost) => lost,
      read: none,
    }),
  };
}
