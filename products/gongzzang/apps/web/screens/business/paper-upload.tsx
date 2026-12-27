/** @jsxImportSource @perfectory/ui */
"use client";

import { FileUpload, type FileUploadProps } from "@perfectory/ui";
import { openPaper, usePhotoAccept } from "@perfectory/ui/photo";
import { useTranslations } from "next-intl";
import { useRef, useState } from "react";
import { DOCUMENT_ACCEPT } from "@/lib/data/business";

/** 서류 하나를 고르는 칸. 고른 자리에서 열어 보고, 열리지 않으면 바로 말해요. 올리는 일은 받는 쪽이 해요. */
export function PaperUpload({
  onPick,
  ...field
}: Pick<FileUploadProps, "label" | "help" | "icon" | "done" | "check"> & {
  /** 올릴 수 있게 연 파일. 새로 고르는 동안과 열리지 않은 뒤에는 `undefined` 라, 앞서 고른 것을 대신 내지 않아요. */
  readonly onPick: (file: File | undefined) => void;
}): React.ReactElement {
  const t = useTranslations("organization.refused");
  const accept = usePhotoAccept(DOCUMENT_ACCEPT);
  const [state, setState] = useState<"opening" | "wrong">();
  const last = useRef<File>(undefined);
  const open = async (picked: File) => {
    last.current = picked;
    setState("opening");
    onPick(undefined);
    const file = await openPaper(picked).catch(() => undefined);
    if (last.current !== picked) return;
    setState(file ? undefined : "wrong");
    if (file) onPick(file);
  };
  return (
    <FileUpload
      {...field}
      accept={accept.split(",")}
      loading={state === "opening"}
      wrong={state === "wrong" ? t("unreadable") : undefined}
      onPick={(file) => void open(file)}
    />
  );
}
