/** @jsxImportSource @perfectory/ui */
"use client";

import { type PanelCard, Skeleton, useNarrow } from "@perfectory/ui";
import { useQuery } from "@tanstack/react-query";
import { complexIndexQuery } from "@/lib/api/complexes";
import { DATA_API_SERVING, fetchSearch } from "@/lib/search/data-api";
import { focusMap } from "@/stores/map";
import { type Complex, useComplexCard } from "../find/complex-list";
import { Heart } from "../find/heart";
import { Failed } from "../find/listing-list";
import { Gone } from "./gone";

/** 담은 산업단지의 카드. 하트로 빼도 이 화면을 떠날 때까지 제자리에 있어요. */
export function useKeptComplexes(ids: readonly string[], kept: readonly string[]): PanelCard[] {
  const cardOf = useComplexCard();
  const narrow = useNarrow();
  const read = useQuery({ ...complexIndexQuery, enabled: ids.length > 0 });
  if (read.isLoadingError) {
    return [
      { id: "failed", children: <Failed of={read.error} again={() => void read.refetch()} /> },
    ];
  }
  if (!read.data) return ids.map((id) => ({ id, children: <Skeleton size="block" /> }));
  const known = new Map(read.data.complexes.map((one) => [one.complex_id, one]));
  return ids.flatMap((id): PanelCard[] => {
    const one = known.get(id);
    if (!one) return kept.includes(id) ? [{ id, children: <Gone of="complex" id={id} /> }] : [];
    const onPress = narrow ? undefined : () => void bringMap(one);
    return [cardOf(one, { onPress, side: <Heart key="heart" of="complex" id={id} /> })];
  });
}

/** 지도를 그 산업단지로 옮겨요. 목록에는 자리가 없어, 이름으로 찾은 답에서 그 번호의 자리를 읽어요. */
async function bringMap({ complex_id, name }: Complex): Promise<void> {
  if (!DATA_API_SERVING) return;
  // 자리를 못 읽어도 판은 열려요.
  const found = await fetchSearch(name).catch(() => null);
  const hit = found?.groups
    .flatMap(({ hits }) => hits)
    .find((one) => one.complex_id === complex_id);
  if (hit?.lat != null && hit.lon != null) focusMap({ lat: hit.lat, lon: hit.lon });
}
