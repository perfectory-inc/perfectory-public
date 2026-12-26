"use client";

import { useNarrow } from "@perfectory/ui";
import { usePathname } from "next/navigation";
import { ROUTES } from "@/lib/routes";
import type { PanelStackEntry } from "./types";
import { usePanelStack } from "./use-panel-stack";

/** 지도에서 누른 자리를 말하는 판. */
const PLACES: ReadonlySet<string> = new Set(["parcel", "complex", "town"]);

/** 휴대폰의 지도에서 연 땅과 산업단지와 동은 지도를 남기고 아래에서 올라와요. 다른 판은 화면을 덮어요. */
export function useLeavesMap(entry: PanelStackEntry | undefined): boolean {
  const onMap = usePathname() === ROUTES.listings.index;
  return onMap && entry?.view === "summary" && PLACES.has(entry.kind);
}

/** 주소가 연 판의 나가는 길. 모두 닫고, 겹쳐 열린 것은 뒤로도 가요. 화면을 덮은 판은 뒤로만 가요. */
export function usePanelWay(): { readonly onBack?: () => void; readonly onClose?: () => void } {
  const { stack, pop, truncate } = usePanelStack();
  const covers = !useLeavesMap(stack.entries.at(-1));
  if (useNarrow() && covers) return { onBack: pop };
  return { ...(stack.entries.length > 1 && { onBack: pop }), onClose: () => truncate(0) };
}
