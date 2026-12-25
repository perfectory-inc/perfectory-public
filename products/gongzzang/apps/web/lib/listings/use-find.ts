"use client";

import { useSearchParams } from "next/navigation";
import { useMemo } from "react";
import { type Find, readFind, writeFind } from "@/lib/listings/address";

export function useFind(): Find {
  const params = useSearchParams();
  return useMemo(() => readFind(params), [params]);
}

/** 지금 주소에서 그것만 바꿔요. 「뒤로」가 조건을 하나씩 되돌리지 않게 새 줄을 쌓지 않아요. */
export function changeFind(change: Partial<Find>): void {
  const { pathname, search } = window.location;
  const query = writeFind(new URLSearchParams(search), change).toString();
  window.history.replaceState(null, "", query ? `${pathname}?${query}` : pathname);
}
