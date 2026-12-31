/** @jsxImportSource @perfectory/ui */
"use client";

import { FileUpload, type FileUploadProps } from "@perfectory/ui";
import { openPaper, usePhotoAccept } from "@perfectory/ui/photo";
import { useRef, useState } from "react";
import { PaperRefused } from "@/lib/api/refusal";
import { DOCUMENT_ACCEPT } from "@/lib/data/business";
import organizationWords from "@/lib/i18n/messages/organization.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { useRefusal } from "@/lib/members/use-refusal";

const useTranslations = translationsFrom(organizationWords);

/** 서류 하나를 고르는 칸. 고른 자리에서 열어 보고, 열리지 않으면 바로 말해요. 올린 뒤 서비스가 거절해도 여기서 말해요. 올리는 일은 받는 쪽이 해요. */
export function PaperUpload({
  file,
  done = file?.name,
  error,
  onPick,
  ...field
}: Pick<FileUploadProps, "label" | "help" | "icon" | "done" | "check"> & {
  /** 이 칸에서 고른 파일. */
  readonly file?: File | undefined;
  /** 서류를 낸 일의 오류. 이 칸의 파일이 거절된 것일 때만 말해요. */
  readonly error?: unknown;
  /** 올릴 수 있게 연 파일. 새로 고르는 동안과 열리지 않은 뒤에는 `undefined` 라, 앞서 고른 것을 대신 내지 않아요. */
  readonly onPick: (file: File | undefined) => void;
}): React.ReactElement {
  const t = useTranslations("organization.refused");
  const refusal = useRefusal();
  const accept = usePhotoAccept(DOCUMENT_ACCEPT);
  const [state, setState] = useState<"opening" | "wrong">();
  const last = useRef<File>(undefined);
  const open = async (picked: File) => {
    last.current = picked;
    setState("opening");
    onPick(undefined);
    const opened = await openPaper(picked).catch(() => undefined);
    if (last.current !== picked) return;
    setState(opened ? undefined : "wrong");
    if (opened) onPick(opened);
  };
  const refused = error instanceof PaperRefused && error.paper === file;
  const wrong = state === "wrong" || refused;
  return (
    <FileUpload
      {...field}
      done={done}
      accept={accept.split(",")}
      loading={state === "opening"}
      wrong={wrong ? refusal(refused && error, t("unreadable")) : undefined}
      onPick={(picked) => void open(picked)}
    />
  );
}
