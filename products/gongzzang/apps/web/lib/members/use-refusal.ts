"use client";

import { PlatformError } from "@perfectory/platform";
import { useTranslations } from "next-intl";
import { useCallback } from "react";
import { isTooLarge, PaperRefused, refusalOf } from "@/lib/api/refusal";
import { wordOf } from "@/lib/i18n/word-of";

/**
 * 거절된 요청을 회원의 말로. 플랫폼의 `code` 는 우리 문장으로 옮기고, 공짱 API 의 거절은 그 `title` 이 이미 회원의 말이에요.
 * 모르는 거절이면 `fallback`.
 */
export function useRefusal(): (error: unknown, fallback: string) => string {
  const t = useTranslations("organization.refused");
  return useCallback(
    (refused, fallback) => {
      const error = refused instanceof PaperRefused ? refused.cause : refused;
      const { code, title } = refusalOf(error);
      if (isTooLarge(error)) return t("too_large");
      const word = typeof code === "string" ? code : "";
      const known = word && wordOf(t, word);
      if (known) return known;
      // The relay's own refusal is in our words (`title`), which no platform service's answer has; so is why and until
      // when a person closed something (`infra/cdn` front.js).
      if (word && word !== "closed" && !(error instanceof PlatformError)) return fallback;
      return typeof title === "string" && title !== "" ? title : fallback;
    },
    [t],
  );
}
