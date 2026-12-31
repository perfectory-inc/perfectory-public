"use client";

import { PlatformError } from "@perfectory/platform";
import { useCallback } from "react";
import { isTooLarge, PaperRefused, refusalOf } from "@/lib/api/refusal";
import organizationWords from "@/lib/i18n/messages/organization.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { wordOf } from "@/lib/i18n/word-of";

const useTranslations = translationsFrom(organizationWords);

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
      const known = typeof code === "string" && wordOf(t, code);
      if (known) return known;
      // The relay's own refusal is in our words (`title`), which no platform service's answer has.
      if (typeof code === "string" && !(error instanceof PlatformError)) return fallback;
      return typeof title === "string" && title !== "" ? title : fallback;
    },
    [t],
  );
}
