/** @jsxImportSource @perfectory/ui */
"use client";

import { type PanelCard, Skeleton } from "@perfectory/ui";
import { isWaiting, useReads } from "@perfectory/ui/read";
import { useState } from "react";
import { type ListingView, listingQuery } from "@/lib/listings/platform";
import { dotsOf } from "@/lib/map/dots-of";
import { usePanelStack } from "@/lib/panel/use-panel-stack";
import { Seen } from "@/parts/card";
import { useListingCard } from "../find/listing-card";
import { Failed } from "../frame/read-panel";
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
  const reads = useReads(shown.map(listingQuery));
  const opened = stack.entries.findLast(({ kind }) => kind === "listing")?.id;
  const goneOf = (id: string): PanelCard[] =>
    kept.includes(id) ? [{ id, children: <Gone of="listing" id={id} /> }] : [];
  const rows = reads.flatMap((read, at) => {
    const id = shown[at] ?? "";
    return read.match<PanelCard[]>({
      waiting: () => [{ id, children: <Skeleton size="block" /> }],
      lost: (lost) => [{ id, children: <Failed lost={lost} /> }],
      read: (view) =>
        view
          ? [
              cardOf(view, {
                current: id === opened,
                onPress: () => open({ kind: "listing", id, view: "summary" }),
              }),
            ]
          : goneOf(id),
    });
  });
  if (ids.length > most) {
    const more = (
      <Seen key={most} onSeen={() => setMost(most + STEP)}>
        <Skeleton size="block" />
      </Seen>
    );
    rows.push({ id: "more", children: more });
  }
  const none = () => [];
  const views = reads.flatMap((read) =>
    read.match<ListingView[]>({ waiting: none, lost: none, read: (view) => (view ? [view] : []) }),
  );
  return { rows, dots: dotsOf(views), settled: !reads.some(isWaiting) };
}
