"use client";

import { Checkbox, FileUpload } from "@gongzzang/ui";
import { useMutation } from "@tanstack/react-query";
import { useTranslations } from "next-intl";
import { type Dispatch, type SetStateAction, useState } from "react";

import { refusalOf } from "@/lib/api/refusal";
import { claimRefusal } from "@/lib/members/brokerages";
import {
  type BusinessAgent,
  type BusinessDocumentKind,
  CERTIFICATE_ACCEPT,
  uploadBusinessDocument,
} from "@/lib/members/businesses";

/** 회사 담당자의 신청 쪽, 채우는 중: 서류는 올린 뒤에야 id 가 있어요. */
export interface AgentDraft {
  powerOfAttorney: string | null;
  sealCertificate: string | null;
}

/** 다 채운 담당자 신청 쪽, 아니면 null. */
export function readyAgent(draft: AgentDraft): BusinessAgent | null {
  const { powerOfAttorney, sealCertificate } = draft;
  return powerOfAttorney && sealCertificate ? { powerOfAttorney, sealCertificate } : null;
}

/** 서류 하나를 올리는 칸: 올리면 그 id 를 넘겨요. `listingId` 를 주면 그 매물에 붙여요. */
export function DocumentUpload({
  kind,
  label,
  uploaded,
  onUploaded,
  listingId,
}: {
  kind: BusinessDocumentKind;
  label: string;
  uploaded: boolean;
  onUploaded: (documentId: string) => void;
  listingId?: string;
}): React.ReactElement {
  const t = useTranslations("business.agent");
  const [refusal, setRefusal] = useState<string | null>(null);
  const upload = useMutation({
    mutationFn: (file: File) => uploadBusinessDocument(kind, file, listingId),
    // 방금 저장한 매물은 몇 초 뒤에야 회원 서비스가 안다. 새 매물 서비스가 사건 상자를 없앨 때 지운다.
    retry: (tried, error) =>
      tried < 5 && String(refusalOf(error).type).endsWith("/document-listing"),
    retryDelay: 2_000,
    onMutate: () => setRefusal(null),
    onSuccess: onUploaded,
    onError: async (error) => setRefusal(await claimRefusal(error)),
  });
  const note = upload.isError ? (refusal ?? t("error")) : uploaded ? t("uploaded") : null;
  return (
    <div className="flex flex-col gap-1">
      <FileUpload
        accept={CERTIFICATE_ACCEPT}
        disabled={upload.isPending}
        onFiles={([file]) => file && upload.mutate(file)}
      >
        {upload.isPending ? t("uploading") : label}
      </FileUpload>
      {note && (
        <p role="status" className={upload.isError ? "text-sm text-error" : "text-sm text-muted"}>
          {note}
        </p>
      )}
    </div>
  );
}

/** 대표가 아닌 회사 담당자의 칸: 켜면 위임장·인감증명서를 받아요. `draft` 가 null 이면 대표 본인이에요. */
export function AgentFields({
  draft,
  onChange,
}: {
  draft: AgentDraft | null;
  onChange: Dispatch<SetStateAction<AgentDraft | null>>;
}): React.ReactElement {
  const t = useTranslations("business.agent");
  return (
    <fieldset className="flex flex-col gap-3">
      <Checkbox
        checked={draft !== null}
        onChange={(event) =>
          onChange(event.target.checked ? { powerOfAttorney: null, sealCertificate: null } : null)
        }
      >
        {t("toggle")}
      </Checkbox>
      {draft && (
        <>
          <p className="text-sm text-muted">{t("help")}</p>
          <DocumentUpload
            kind="power_of_attorney"
            label={t("powerOfAttorney")}
            uploaded={draft.powerOfAttorney !== null}
            onUploaded={(id) => onChange((now) => now && { ...now, powerOfAttorney: id })}
          />
          <DocumentUpload
            kind="seal_certificate"
            label={t("sealCertificate")}
            uploaded={draft.sealCertificate !== null}
            onUploaded={(id) => onChange((now) => now && { ...now, sealCertificate: id })}
          />
        </>
      )}
    </fieldset>
  );
}
