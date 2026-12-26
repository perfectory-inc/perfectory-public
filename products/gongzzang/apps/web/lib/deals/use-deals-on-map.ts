import { queryOptions, type UseQueryResult, useQueries } from "@tanstack/react-query";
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

const together = <T>(reads: UseQueryResult<T>[]) => ({
  answers: reads.flatMap(({ data }) => data ?? []),
  failed: reads.some(({ isLoadingError }) => isLoadingError),
  again: () => {
    for (const read of reads) if (read.isLoadingError) void read.refetch();
  },
});

/** 지도에 보이는 곳의 실거래. 지도와, 켠 것을 말하는 칩과, 레이어 창이 같은 답을 본다. */
export function useDealsOnMap() {
  const kinds = useMapStore((state) => state.layers.deals.kinds);
  const seen = useMapStore((state) => state.dealsSeen);
  const level: DealRegions["level"] = seen?.level === "sigungu" ? "sigungu" : "legal_dong";
  const regions = useQueries({
    queries: (seen ? kinds : []).map((kind) => regionsQuery(kind, level)),
    combine: together,
  });
  const cells = useQueries({
    queries: (kinds.length > 0 ? (seen?.squares ?? []) : []).map(cellQuery),
    combine: together,
  });
  return {
    level,
    regions: regions.answers,
    cells: cells.answers,
    failed: regions.failed || cells.failed,
    again: () => {
      regions.again();
      cells.again();
    },
  };
}
