"use client";

import { useNarrow } from "@perfectory/ui";
import type { Route } from "next";
import { useRouter } from "next/navigation";
import { ROUTES } from "@/lib/routes";

/**
 * 내 정보 옆에 서는 판의 나가는 길. PC 는 닫고, 판이 화면을 덮는 휴대폰은 뒤로 가요. `back` 을 주면 그 앞의 판으로
 * 돌아가고, `close` 는 닫으면 갈 곳이에요.
 */
export function useWayOut(
  back?: string,
  close: string = ROUTES.me.index,
): {
  readonly onBack?: () => void;
  readonly onClose?: () => void;
} {
  const router = useRouter();
  const narrow = useNarrow();
  const to = (path: string) => () => router.push(path as Route);
  if (narrow) return { onBack: to(back ?? ROUTES.me.index) };
  return { ...(back && { onBack: to(back) }), onClose: to(close) };
}
