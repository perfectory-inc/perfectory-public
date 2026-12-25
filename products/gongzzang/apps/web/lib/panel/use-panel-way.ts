"use client";

import { useNarrow } from "@perfectory/ui";
import { usePanelStack } from "./use-panel-stack";

/** 주소가 연 판의 나가는 길. PC 는 모두 닫고, 겹쳐 열린 것은 뒤로도 가요. 판이 화면을 덮는 휴대폰은 뒤로만 가요. */
export function usePanelWay(): { readonly onBack?: () => void; readonly onClose?: () => void } {
  const { stack, pop, truncate } = usePanelStack();
  const narrow = useNarrow();
  if (narrow) return { onBack: pop };
  return { ...(stack.entries.length > 1 && { onBack: pop }), onClose: () => truncate(0) };
}
