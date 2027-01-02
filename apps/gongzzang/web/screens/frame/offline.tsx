/** @jsxImportSource @perfectory/ui */
"use client";

import { useOffline } from "next/offline";
import { useTranslations } from "next-intl";
import { TopNote } from "@/parts/shell";

/** 인터넷이 끊긴 동안 늘 보이는 한마디. 그동안 누른 메뉴는 이어지면 저절로 열려요(`experimental.useOffline`). */
export function Offline(): React.ReactElement | null {
  const t = useTranslations("frame");
  return useOffline() ? <TopNote>{t("offline")}</TopNote> : null;
}
