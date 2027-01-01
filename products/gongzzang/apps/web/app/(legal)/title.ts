import type { Metadata } from "next";
import { getTranslations } from "next-intl/server";

/** 읽는 글 하나의 제목. */
export async function titled(name: "terms" | "privacy" | "company" | "sources"): Promise<Metadata> {
  const t = await getTranslations();
  return { title: t("meta.of", { what: t(`legal.${name}`) }) };
}
