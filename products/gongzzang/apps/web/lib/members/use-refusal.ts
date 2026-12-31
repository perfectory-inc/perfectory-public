"use client";

import { PlatformError } from "@perfectory/platform";
import { useTranslations } from "next-intl";
import type { ReactNode } from "react";
import { notDone } from "@/lib/api/not-done";
import { isTooLarge, PaperRefused, refusalOf } from "@/lib/api/refusal";
import { wordOf } from "@/lib/i18n/word-of";

/**
 * 거절된 이유를 회원의 말로. 플랫폼의 `code` 는 우리 문장으로 옮기고, 공짱 API 의 거절은 그 `title` 이 이미 회원의 말이에요.
 * 모르는 거절이면 없어요.
 */
export function useWhy(): (error: unknown) => string | undefined {
  const t = useTranslations("organization.refused");
  return (refused) => {
    const error = refused instanceof PaperRefused ? refused.cause : refused;
    const { code, title } = refusalOf(error);
    if (isTooLarge(error)) return t("too_large");
    const known = typeof code === "string" ? wordOf(t, code) : undefined;
    if (known) return known;
    // The relay's own refusal is in our words (`title`), which no platform service's answer has.
    if (typeof code === "string" && !(error instanceof PlatformError)) return undefined;
    return typeof title === "string" && title !== "" ? title : undefined;
  };
}

/** 하지 못했다는 말: 이유를 알면 그것이고, 모르면 `fallback` 이에요. */
export function useRefusal(): (error: unknown, fallback: string) => ReactNode {
  const why = useWhy();
  return (error, fallback) => notDone(error, fallback, why(error));
}
