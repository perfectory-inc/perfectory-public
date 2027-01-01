/** @jsxImportSource @perfectory/ui */
"use client";

import { type PanelCard, Skeleton } from "@perfectory/ui";
import { useRead } from "@perfectory/ui/read";
import { complexesQuery } from "@/lib/api/complexes";
import type { Kept } from "@/lib/data/interests";
import { useComplexCard } from "../find/complex-list";
import { Heart } from "../find/heart";
import { lostCard } from "../frame/read-panel";
import { Gone } from "./gone";

/** 담은 산업단지의 카드. 하트로 빼도 이 화면을 떠날 때까지 제자리에 있어요. */
export function useKeptComplexes({ ids, now }: Kept): PanelCard[] {
  const cardOf = useComplexCard();
  return useRead(ids.length > 0 ? complexesQuery : null).match<PanelCard[]>({
    waiting: () => ids.map((id) => ({ id, children: <Skeleton size="block" /> })),
    lost: (lost) => [lostCard(lost)],
    read: (complexes) => {
      const known = new Map(complexes?.map((one) => [one.complex_id, one]));
      return ids.flatMap((id): PanelCard[] => {
        const one = known.get(id);
        if (one) return [cardOf(one, { side: <Heart key="heart" of="complex" id={id} /> })];
        return now.includes(id) ? [{ id, children: <Gone of="complex" id={id} /> }] : [];
      });
    },
  });
}
