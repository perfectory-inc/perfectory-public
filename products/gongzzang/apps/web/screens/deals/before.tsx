/** @jsxImportSource @perfectory/ui */
"use client";

import { useTranslations } from "next-intl";
import { ComingPanel } from "../frame/read-panel";
import { useSellOut } from "../me/way-out";
import { BeforeAsking } from "../sell/asking-board";

/** 물음들을 받는 동안의 판. */
export function Opening({ of }: { readonly of: "help" | "agent" }): React.ReactElement {
  const t = useTranslations("deals");
  return <ComingPanel title={t(`${of}.title`)} way={useSellOut()} board={BeforeAsking} />;
}
