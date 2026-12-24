"use client";

import { isHTTPError } from "ky";
import { useTranslations } from "next-intl";
import { refusalOf } from "@/lib/api/refusal";

/**
 * 거절된 요청을 회원의 말로. 플랫폼의 `code` 는 우리 문장으로 옮기고, 공짱 API 의 거절은 그 `title` 이 이미 회원의 말이에요.
 * 모르는 거절이면 `fallback`.
 */
export function useRefusal(): (error: unknown, fallback: string) => string {
  const t = useTranslations("organization.refused");
  return (error, fallback) => {
    const { code, title } = refusalOf(error);
    // The size limit stands before the service: its answer carries no code.
    if (isHTTPError(error) && error.response.status === 413) return t("too_large");
    if (typeof code === "string") return t.has(code) ? t(code) : fallback;
    return typeof title === "string" && title !== "" ? title : fallback;
  };
}
