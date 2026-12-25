/** @jsxImportSource @perfectory/ui */
"use client";

import { type PanelCard, Skeleton } from "@perfectory/ui";
import { useQueries } from "@tanstack/react-query";
import { useState } from "react";
import { fetchListing, listingPanelKey } from "@/lib/listings/platform";
import { usePanelStack } from "@/lib/panel/use-panel-stack";
import { Seen } from "@/parts/card";
import { useListingCard } from "../find/listing-card";
import { Failed } from "../find/listing-list";
import { dotsOf } from "../frame/use-on-map";
import { Gone } from "./gone";

/** 한 번에 읽는 매물의 수. 끝까지 굴리면 그만큼 더 읽어요. */
const STEP = 20;

/**
 * 번호로 아는 매물들의 카드와, 지도에 놓을 자리. 볼 수 없게 된 매물은 `kept` 에 있으면 빼는 줄로 남고, 최근 본
 * 것이면 없어져요.
 */
export function useListingRows(ids: readonly string[], kept: readonly string[]) {
  const { stack, open } = usePanelStack();
  const cardOf = useListingCard();
  const [most, setMost] = useState(STEP);
  const shown = ids.slice(0, most);
  const reads = useQueries({
    queries: shown.map((id) => ({
      queryKey: listingPanelKey(id),
      queryFn: ({ signal }: { signal: AbortSignal }) => fetchListing(id, signal),
      staleTime: 60_000,
    })),
  });
  const opened = stack.entries.findLast(({ kind }) => kind === "listing")?.id;
  const rows = shown.flatMap((id, at): PanelCard[] => {
    const read = reads[at];
    if (read?.isLoadingError) {
      return [{ id, children: <Failed again={() => void read.refetch()} /> }];
    }
    if (read?.data === null) {
      return kept.includes(id) ? [{ id, children: <Gone of="listing" id={id} /> }] : [];
    }
    if (!read?.data) return [{ id, children: <Skeleton size="block" /> }];
    return [
      cardOf(read.data, {
        current: id === opened,
        onPress: () => open({ kind: "listing", id, view: "summary" }),
      }),
    ];
  });
  if (ids.length > most) {
    const more = (
      <Seen key={most} onSeen={() => setMost(most + STEP)}>
        <Skeleton size="block" />
      </Seen>
    );
    rows.push({ id: "more", children: more });
  }
  const dots = dotsOf(reads.flatMap(({ data }) => data ?? []));
  return { rows, dots, settled: reads.every(({ isPending }) => !isPending) };
}
