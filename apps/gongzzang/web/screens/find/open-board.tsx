/** @jsxImportSource @perfectory/ui */
"use client";

import type { ReactNode } from "react";
import { usePanelStack } from "@/lib/panel/use-panel-stack";
import { Board } from "@/parts/board";
import { Opened } from "./opened";

/** 주소의 `?p=` 가 판을 여는 화면. */
export function OpenBoard({
  behind,
  children,
}: {
  readonly behind?: ReactNode;
  readonly children?: ReactNode;
}): React.ReactElement {
  const top = usePanelStack().stack.entries.at(-1);
  return (
    <Board behind={behind} opened={top && <Opened entry={top} />}>
      {children}
    </Board>
  );
}
