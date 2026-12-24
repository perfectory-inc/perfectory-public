"use client";

import { Badge, FileUpload } from "@gongzzang/ui";
import { useMutation } from "@tanstack/react-query";
import { useTranslations } from "next-intl";

import { useRefusal } from "@/components/members/refused";
import { DOCUMENT_ACCEPT, type DocumentKind, uploadDocument } from "@/lib/members/organizations";

/** 서류 하나를 올리는 줄: 올리면 그 id 를 넘겨요. `listingId` 를 주면 그 매물에 붙여요. */
export function PaperUpload({
  kind,
  label,
  hint,
  uploaded,
  onUploaded,
  listingId,
}: {
  readonly kind: DocumentKind;
  readonly label: string;
  readonly hint?: string;
  readonly uploaded: boolean;
  readonly onUploaded: (documentId: string) => void;
  readonly listingId?: string;
}): React.ReactElement {
  const t = useTranslations("organization.paper");
  const refusal = useRefusal();
  const upload = useMutation({
    mutationFn: (file: File) => uploadDocument(kind, file, listingId),
    onSuccess: (document) => onUploaded(document.document_id),
  });
  return (
    <div className="flex flex-col gap-1">
      <div className="flex min-h-12 items-center justify-between gap-3 rounded-md border border-hairline px-4 py-1">
        <span className="flex flex-wrap items-baseline gap-x-2 text-sm text-ink">
          {label}
          {hint && <span className="text-caption text-muted">{hint}</span>}
        </span>
        <span className="flex items-center gap-2">
          {uploaded && !upload.isPending && (
            <Badge variant="done" role="status">
              {t("uploaded")}
            </Badge>
          )}
          <FileUpload
            variant="link"
            className="shrink-0 px-0"
            accept={DOCUMENT_ACCEPT}
            disabled={upload.isPending}
            onFiles={([file]) => file && upload.mutate(file)}
          >
            <span className="sr-only">{label} </span>
            {t(upload.isPending ? "uploading" : uploaded ? "again" : "upload")}
          </FileUpload>
        </span>
      </div>
      {upload.isError && (
        <p role="alert" className="text-sm text-error">
          {refusal(upload.error, t("error"))}
        </p>
      )}
    </div>
  );
}
