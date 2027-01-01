/** @jsxImportSource @perfectory/ui */
"use client";

import { useNarrow } from "@perfectory/ui";
import { type ReactNode, useEffect, useState } from "react";
import { Slot } from "@/parts/board";
import { Drawer } from "@/parts/drawer";
import { OpenBoard } from "../find/open-board";
import { MapArea, MapBoard } from "../frame/map-board";

/** 묻는 판의 자리. 휴대폰에서 주소를 물을 때(`onMap`)는 땅을 누를 수 있게 지도를 남기고 반만 올라와요. */
export function AskingBoard({
  onMap,
  reset,
  wide,
  children,
}: {
  readonly onMap: boolean;
  /** 바뀌면 판이 처음 높이로 돌아와요. */
  readonly reset?: string;
  /** PC 의 자리. 없으면 판 하나가 지도 위에 서요. */
  readonly wide?: React.ReactElement;
  readonly children: ReactNode;
}): React.ReactElement {
  const narrow = useNarrow();
  // 서버와 첫 그림에서는 휴대폰인지 몰라요.
  const [known, setKnown] = useState(false);
  useEffect(() => setKnown(true), []);
  if (known && narrow && onMap) {
    return (
      <OpenBoard behind={<MapArea />}>
        <Drawer stops={["56%"]} room={68} onTabBar={false} {...(reset && { reset })}>
          {children}
        </Drawer>
      </OpenBoard>
    );
  }
  return (
    wide ?? (
      <MapBoard>
        <Slot>{children}</Slot>
      </MapBoard>
    )
  );
}
