/** @jsxImportSource @perfectory/ui */
"use client";

import { useOffline } from "next/offline";
import commonWords from "@/lib/i18n/ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { TopNote } from "@/parts/shell";

const useTranslations = translationsFrom(commonWords);

/** 인터넷이 끊긴 동안 늘 보이는 한마디. 그동안 누른 메뉴는 이어지면 저절로 열려요(`experimental.useOffline`). */
export function Offline(): React.ReactElement | null {
  const t = useTranslations("frame");
  return useOffline() ? <TopNote>{t("offline")}</TopNote> : null;
}
