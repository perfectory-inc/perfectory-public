"use client";

import { Badge, Button, FileUpload } from "@gongzzang/ui";
import { useMutation } from "@tanstack/react-query";
import { useTranslations } from "next-intl";

import { Inquiry } from "@/components/members/inquiry";
import { useRefusal } from "@/components/members/refused";
import { refusalOf } from "@/lib/api/refusal";
import { usePhotoAccept } from "@/lib/media/heic";
import { DOCUMENT_ACCEPT, type DocumentKind, uploadDocument } from "@/lib/members/organizations";

/** 서류 하나를 올리는 줄: 올리면 그 id 를 넘겨요. `listingId` 를 주면 그 매물에 붙여요. `stated` 가 있는 서류는 회원이 확인해야(true) 올릴 수 있고, 그 전에 누르면 `onUnstated` 예요. */
export function PaperUpload({
  kind,
  label,
  hint,
  uploaded,
  onUploaded,
  listingId,
  stated,
  onUnstated,
}: {
  readonly kind: DocumentKind;
  readonly label: string;
  readonly hint?: string;
  readonly uploaded: boolean;
  readonly onUploaded: (documentId: string) => void;
  readonly listingId?: string;
  readonly stated?: boolean;
  readonly onUnstated?: () => void;
}): React.ReactElement {
  const t = useTranslations("organization.paper");
  const refusal = useRefusal();
  const accept = usePhotoAccept(DOCUMENT_ACCEPT);
  const upload = useMutation({
    mutationFn: (file: File) => uploadDocument(kind, file, { listingId, stated }),
    // 방금 저장한 매물은 몇 초 뒤에야 회원 서비스가 안다. 새 매물 서비스가 사건 상자를 없앨 때 지운다.
    retry: (tried, error) => tried < 5 && refusalOf(error).code === "listing",
    retryDelay: 2_000,
    onSuccess: (document) => onUploaded(document.document_id),
  });
  const words = (
    <>
      <span className="sr-only">{label} </span>
      {t(upload.isPending ? "uploading" : uploaded ? "again" : "upload")}
    </>
  );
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
          {stated === false && !upload.isPending ? (
            <Button type="button" variant="link" className="shrink-0 px-0" onClick={onUnstated}>
              {words}
            </Button>
          ) : (
            <FileUpload
              variant="link"
              className="shrink-0 px-0"
              accept={accept}
              disabled={upload.isPending}
              onFiles={([file]) => file && upload.mutate(file)}
            >
              {words}
            </FileUpload>
          )}
        </span>
      </div>
      {upload.isError && (
        <p role="alert" className="text-sm text-error">
          {refusal(upload.error, t("error"))}
        </p>
      )}
      <UploadInquiry error={upload.error} />
    </div>
  );
}

/** 하루 한도는 사람이 닿지 않는 수라, 닿았다면 우리 잘못일 수 있어요. */
export function UploadInquiry({ error }: { readonly error: unknown }): React.ReactElement | null {
  return refusalOf(error).code === "too_many_uploads" ? <Inquiry /> : null;
}
