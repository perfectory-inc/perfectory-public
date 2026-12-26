/** @jsxImportSource @perfectory/ui */
"use client";

import { FileUpload } from "@perfectory/ui";
import { usePhotoAccept } from "@perfectory/ui/photo";
import { useTranslations } from "next-intl";
import { DOCUMENT_ACCEPT } from "@/lib/data/business";

/** 대표를 대신하는 직원이 내는 서류. */
export type AgentPaper = "power_of_attorney" | "seal_certificate";

/** 서류 하나를 고르는 칸. 고른 파일은 낼 때 올려요. */
export function AgentPaperField({
  kind,
  file,
  onPick,
}: {
  readonly kind: AgentPaper;
  readonly file: File | undefined;
  readonly onPick: (file: File) => void;
}): React.ReactElement {
  const t = useTranslations(`business.paper.${kind}`);
  const accept = usePhotoAccept(DOCUMENT_ACCEPT);
  return (
    <FileUpload
      label={t("name")}
      help={t("help")}
      accept={accept.split(",")}
      done={file?.name}
      onPick={onPick}
      {...(!file && { check: t("check") })}
    />
  );
}
