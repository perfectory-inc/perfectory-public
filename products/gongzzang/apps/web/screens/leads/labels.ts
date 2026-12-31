"use client";

import { useQuery } from "@tanstack/react-query";
import { type Area, areaNamesQuery, shortArea } from "@/lib/data/regions";
import leadsWords from "@/lib/i18n/messages/leads.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { groupOf, useDay } from "../notifications/when";

const useTranslations = translationsFrom(leadsWords);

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

/** 활동지역 번호들과 그 이름. 아직 읽는 중이거나 없어진 번호는 번호 없이 빠져요. */
export function useAreaLabels(
  codes: readonly string[],
): (some: readonly string[]) => readonly { readonly code: string; readonly label: string }[] {
  const labelOf = useAreaLabel();
  const { data } = useQuery(areaNamesQuery(codes));
  return (some) =>
    some.flatMap((code) => {
      const area = data?.get(code);
      return area ? [{ code, label: labelOf({ ...area, code }) }] : [];
    });
}
