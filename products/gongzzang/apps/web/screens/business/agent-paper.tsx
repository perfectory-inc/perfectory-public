/** @jsxImportSource @perfectory/ui */
"use client";

import { useTranslations } from "next-intl";
import { useMembership } from "../frame/member";
import { PaperUpload } from "./paper-upload";

/** 대표를 대신하는 직원이 내는 서류. */
export type AgentPaper = "power_of_attorney" | "seal_certificate";

/** 그 서류는 몇 달 안에 뗀 것이어야 하는지. 정해 둔 것이 없으면 `none` 이에요. */
export const useMonthsOf = (kind: AgentPaper): number | "none" =>
  useMembership()
    ?.claim_papers.by_claimant.find(({ claimant }) => claimant === "business_agent")
    ?.papers.find((paper) => paper.kind === kind)?.issued_within_months ?? "none";

/** 서류 하나를 고르는 칸. 고른 파일은 낼 때 올려요. */
export function AgentPaperField({
  kind,
  file,
  error,
  onPick,
}: {
  readonly kind: AgentPaper;
  readonly file: File | undefined;
  readonly error: unknown;
  readonly onPick: (file: File | undefined) => void;
}): React.ReactElement {
  const t = useTranslations(`business.paper.${kind}`);
  const months = useMonthsOf(kind);
  return (
    <PaperUpload
      label={t("name")}
      help={t("help", { months })}
      file={file}
      error={error}
      onPick={onPick}
      {...(!file && { check: t("check") })}
    />
  );
}
