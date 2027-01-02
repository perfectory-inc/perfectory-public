/** @jsxImportSource @perfectory/ui */
"use client";

import { useTranslations } from "next-intl";
import type { ReactNode } from "react";
import { ReadPanel as Framed, type ReadPanelProps } from "../frame/read-panel";
import { useWayOut } from "./way-out";

/** 내 정보 옆의 판. `back` 을 주면 그 앞의 판으로 돌아가요. */
export function ReadPanel<T>({
  back,
  ...rest
}: Omit<ReadPanelProps<T>, "way" | "none"> & { readonly back?: string }): ReactNode {
  const t = useTranslations("me.waiting.gone");
  return <Framed way={useWayOut(back)} none={{ title: t("title"), what: t("what") }} {...rest} />;
}
