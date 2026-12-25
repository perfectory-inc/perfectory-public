/** @jsxImportSource @perfectory/ui */
"use client";

import { usePathname } from "next/navigation";
import type { ReactNode } from "react";
import { ROUTES } from "@/lib/routes";
import { Slot } from "@/parts/board";
import { MapBoard } from "../frame/map-board";
import { MePanel } from "./me-panel";

/** 내 정보와, 그 옆에 열리는 판(`/me/…`). 휴대폰에서는 옆의 판이 내 정보를 덮어요. */
export function Mine({ children }: { readonly children: ReactNode }): React.ReactElement {
  const alone = usePathname() === ROUTES.me.index;
  return (
    <MapBoard>
      <Slot covered={!alone}>
        <MePanel />
      </Slot>
      {!alone && <Slot second>{children}</Slot>}
    </MapBoard>
  );
}
