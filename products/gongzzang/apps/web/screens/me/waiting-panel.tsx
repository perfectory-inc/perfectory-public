/** @jsxImportSource @perfectory/ui */
"use client";

import { useTranslations } from "next-intl";
import type { ComponentProps } from "react";
import { WaitingPanel as Waiting } from "../frame/waiting-panel";
import { useWayOut } from "./way-out";

/** 내 정보 옆의 판이 기다릴 때. `back` 을 주면 그 앞의 판으로 돌아가요. */
export function WaitingPanel({
  back,
  ...rest
}: Omit<ComponentProps<typeof Waiting>, "way" | "none"> & {
  readonly back?: string;
}): React.ReactElement {
  const t = useTranslations("me.waiting.gone");
  return <Waiting way={useWayOut(back)} none={{ title: t("title"), what: t("what") }} {...rest} />;
}
