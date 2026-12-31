/** @jsxImportSource @perfectory/ui */
"use client";

import businessWords from "@/lib/i18n/messages/business.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { PaperUpload } from "./paper-upload";

const useTranslations = translationsFrom(businessWords);

/** 대표를 대신하는 직원이 내는 서류. */
export type AgentPaper = "power_of_attorney" | "seal_certificate";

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
  return (
    <PaperUpload
      label={t("name")}
      help={t("help")}
      file={file}
      error={error}
      onPick={onPick}
      {...(!file && { check: t("check") })}
    />
  );
}
