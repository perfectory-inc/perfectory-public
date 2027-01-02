"use client";

import { useRead } from "@perfectory/ui/read";
import { useTranslations } from "next-intl";
import { useAside } from "@/lib/aside";
import { type Area, areaNamesQuery, shortArea } from "@/lib/data/regions";
import { groupOf, useDay } from "../notifications/when";

/** 시·도 번호의 길이: 그 안 전부예요. */
const WIDE = 2;

/** 활동지역의 이름: 시·군·구는 「안산시 상록구」, 시·도는 「경기도 전체」. */
export function useAreaLabel(): (area: Pick<Area, "code" | "full_name">) => string {
  const t = useTranslations("leads");
  return (area) =>
    area.code.replace(/0+$/, "").length <= WIDE
      ? t("all", { name: area.full_name })
      : shortArea(area);
}

/** 의뢰가 온 날: 「오늘 도착」, 그 앞의 것은 「12월 23일 도착」. */
export function useCame(): (told_at: string) => string {
  const t = useTranslations("leads");
  const day = useDay();
  return (at) => {
    const now = Date.now();
    return groupOf(at, now) === "today" ? t("cameToday") : t("came", { day: day(at, now) });
  };
}

/** 활동지역 번호들과 그 이름. 이름을 아직 모르거나 없어진 번호는 빠져요. */
export function useAreaLabels(
  codes: readonly string[],
): (some: readonly string[]) => readonly { readonly code: string; readonly label: string }[] {
  const labelOf = useAreaLabel();
  const names = useAside(useRead(areaNamesQuery(codes)), "regions");
  return (some) =>
    some.flatMap((code) => {
      const area = names?.get(code);
      return area ? [{ code, label: labelOf({ ...area, code }) }] : [];
    });
}
