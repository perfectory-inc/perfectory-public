/** @jsxImportSource @perfectory/ui */
"use client";

import { type PanelCard, Skeleton } from "@perfectory/ui";
import { useQuery } from "@tanstack/react-query";
import { complexIndexQuery } from "@/lib/api/complexes";
import { useComplexCard } from "../find/complex-list";
import { Heart } from "../find/heart";
import { Failed } from "../find/listing-list";
import { Gone } from "./gone";

/** 담은 산업단지의 카드. 하트로 빼도 이 화면을 떠날 때까지 제자리에 있어요. */
export function useKeptComplexes(ids: readonly string[], kept: readonly string[]): PanelCard[] {
  const cardOf = useComplexCard();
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
    return [cardOf(one, { side: <Heart key="heart" of="complex" id={id} /> })];
  });
}
