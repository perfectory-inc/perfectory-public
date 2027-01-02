"use client";

import { BottomSheet } from "@perfectory/ui";
import { LostReads } from "@perfectory/ui/read";
import { type ReactNode, useEffect, useState } from "react";

/** 지도를 남기고 아래에서 올라온 휴대폰의 판. 수는 px, `%` 는 다 올린 높이의 몫이에요. */
export function Drawer({
  stops,
  room,
  up = false,
  reset,
  covered = false,
  onTabBar,
  onClose,
  children,
}: {
  stops: readonly (number | `${number}%`)[];
  /** 다 올렸을 때 위에 남기는 자리(px). */
  room: number;
  /** 눌러야 할 것이 있어 한 자리 올라온 채로 서요. */
  up?: boolean;
  /** 바뀌면 처음 자리로 내려와요. */
  reset?: string | null;
  /** 다른 판이 덮었어요. 굴린 자리는 남아요. */
  covered?: boolean;
  onTabBar: boolean;
  onClose?: () => void;
  children: ReactNode;
}): React.ReactElement {
  const [at, setAt] = useState(0);
  // biome-ignore lint/correctness/useExhaustiveDependencies: 바뀐 때가 내려올 때예요.
  useEffect(() => setAt(0), [reset]);
  useEffect(() => {
    if (up) setAt((now) => Math.max(now, 1));
  }, [up]);
  const [low = 0] = stops;
  const share =
    typeof low === "number" ? `${low}px` : `calc((100% - ${room}px) * ${low.slice(0, -1)} / 100)`;
  return (
    <>
      {!covered && <div className="board__low" style={{ height: share }} />}
      <div
        className={covered ? "board__drawer board__drawer--covered" : "board__drawer"}
        inert={covered}
      >
        <BottomSheet
          stops={[...stops]}
          at={at}
          onStop={setAt}
          room={room}
          onTabBar={onTabBar}
          {...(onClose && { onClose })}
        >
          <LostReads>{children}</LostReads>
        </BottomSheet>
      </div>
    </>
  );
}
