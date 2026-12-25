"use client";

import { formatClock } from "@perfectory/korean";
import type { Conversation } from "@perfectory/platform/member";
import { useTranslations } from "next-intl";
import { refusalOf } from "@/lib/api/refusal";
import { lotOf } from "../find/listing-card";
import { dayOf, useDay } from "../notifications/when";

/** 「솔안리 315 공장」. 주소를 아직 모르면 분류만. */
export function useShortName(): (of: {
  readonly address?: string | null | undefined;
  readonly category?: string | null | undefined;
}) => string {
  const words = useTranslations("listings.values.Category");
  return ({ address, category }) =>
    [address && lotOf(address), category && words.has(category) && words(category)]
      .filter(Boolean)
      .join(" ");
}

/** 대화의 상대: 이름과, 누구인지. 매물이 없는 대화는 의뢰의 담당자와 나누는 것이에요. */
export function useOther(): (of: Conversation) => { readonly name: string; readonly role: string } {
  const t = useTranslations("talks");
  return ({ other, listing, for_a_buyer }) => ({
    name: other.name ?? t("left"),
    role: t(`role.${for_a_buyer ? "forBuyer" : listing ? other.kind : "deal"}`),
  });
}

/** 만나는 때: 「12월 29일 화요일 오전 10:00」. */
export function useVisitWhen(): (at: string, now: number) => string {
  const dayText = useDay(true);
  return (at, now) => `${dayText(at, now)} ${formatClock(at)}`;
}

/** 약속에 한 일이 거절된 까닭. */
export function useVisitRefusal(): (error: unknown) => string {
  const t = useTranslations("talks.visit");
  return (error) => {
    const why = `refused.${refusalOf(error).code}`;
    return t(t.has(why) ? why : "failed");
  };
}

/** 목록의 때: 오늘은 「오후 2:14」, 어제는 「어제」, 그 앞은 「12월 23일」. */
export function useLastWhen(): (at: string, now: number) => string {
  const t = useTranslations("talks");
  const dayText = useDay();
  return (at, now) => {
    const days = dayOf(now) - dayOf(Date.parse(at));
    if (days <= 0) return formatClock(at);
    return days === 1 ? t("yesterday") : dayText(at, now);
  };
}
