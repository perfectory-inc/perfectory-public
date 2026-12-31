"use client";

import { formatClock } from "@perfectory/korean";
import type { ComingVisit, Conversation } from "@perfectory/platform/member";
import { useEffect, useReducer } from "react";
import { refusalOf } from "@/lib/api/refusal";
import talksWords from "@/lib/i18n/messages/talks.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { wordOf } from "@/lib/i18n/word-of";
import { listingWords } from "@/lib/listings/words";
import { lotOf } from "../find/listing-card";
import { dayOf, useDay } from "../notifications/when";

const useTranslations = translationsFrom(listingWords, talksWords);

/** 브라우저가 기다릴 수 있는 가장 긴 때, 24일쯤. */
const LONGEST_WAIT_MS = 2 ** 31 - 1;

/** 「솔안리 315 공장」. 주소를 아직 모르면 분류만. */
export function useShortName(): (of: {
  readonly address?: string | null | undefined;
  readonly category?: string | null | undefined;
}) => string {
  const words = useTranslations("listings.values.Category");
  return ({ address, category }) =>
    [address && lotOf(address), category && wordOf(words, category)].filter(Boolean).join(" ");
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

/** 아직 오지 않은 약속만. 회원 서비스는 그날이 끝날 때까지 주지만, 만날 때가 지나면 보고 있는 화면에서도 사라져요. */
export function useAhead(visit: ComingVisit | null): ComingVisit | undefined {
  const at = visit ? Date.parse(visit.starts_at) : 0;
  const [woken, wake] = useReducer((times: number) => times + 1, 0);
  // biome-ignore lint/correctness/useExhaustiveDependencies: 깨어날 때마다 남은 때를 다시 재요.
  useEffect(() => {
    const left = at - Date.now();
    if (left <= 0) return;
    const timer = setTimeout(wake, Math.min(left + 50, LONGEST_WAIT_MS));
    return () => clearTimeout(timer);
  }, [at, woken]);
  return visit && at > Date.now() ? visit : undefined;
}

/** 약속에 한 일이 거절된 까닭. */
export function useVisitRefusal(): (error: unknown) => string {
  const t = useTranslations("talks.visit");
  return (error) => {
    return wordOf(t, `refused.${refusalOf(error).code}`) ?? t("failed");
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
