"use client";

import { Input, Label } from "@gongzzang/ui";
import { useMutation } from "@tanstack/react-query";
import { useTranslations } from "next-intl";
import { type Dispatch, type SetStateAction, useState } from "react";

import { claimRefusal } from "@/lib/members/brokerages";
import {
  type BusinessAgent,
  type BusinessDocumentKind,
  CERTIFICATE_ACCEPT,
  uploadBusinessDocument,
} from "@/lib/members/businesses";

/** 회사 담당자의 신청 쪽, 채우는 중: 서류는 올린 뒤에야 id 가 있어요. */
export interface AgentDraft {
  representativeName: string;
  powerOfAttorney: string | null;
  sealCertificate: string | null;
}

/** 다 채운 담당자 신청 쪽, 아니면 null. */
export function readyAgent(draft: AgentDraft): BusinessAgent | null {
  const { representativeName, powerOfAttorney, sealCertificate } = draft;
  return representativeName.trim() && powerOfAttorney && sealCertificate
    ? { representativeName, powerOfAttorney, sealCertificate }
    : null;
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
    onMutate: () => setRefusal(null),
    onSuccess: onUploaded,
    onError: async (error) => setRefusal(await claimRefusal(error)),
  });
  const note = upload.isError ? (refusal ?? t("error")) : uploaded ? t("uploaded") : null;
  return (
    <div className="flex flex-col gap-1">
      <label className="inline-block cursor-pointer text-sm underline">
        {upload.isPending ? t("uploading") : label}
        <input
          type="file"
          accept={CERTIFICATE_ACCEPT}
          className="sr-only"
          disabled={upload.isPending}
          onChange={(event) => {
            const file = event.target.files?.[0];
            if (file) upload.mutate(file);
            event.target.value = "";
          }}
        />
      </label>
      {note && (
        <p
          role="status"
          className={
            upload.isError
              ? "text-sm text-[var(--color-error)]"
              : "text-sm text-[var(--color-muted)]"
          }
        >
          {note}
        </p>
      )}
    </div>
  );
}

/** 대표가 아닌 회사 담당자의 칸: 켜면 대표자명과 위임장·인감증명서를 받아요. `draft` 가 null 이면 대표 본인이에요. */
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
      <label className="flex items-center gap-2 text-sm">
        <input
          type="checkbox"
          checked={draft !== null}
          onChange={(event) =>
            onChange(
              event.target.checked
                ? { representativeName: "", powerOfAttorney: null, sealCertificate: null }
                : null,
            )
          }
        />
        {t("toggle")}
      </label>
      {draft && (
        <>
          <p className="text-sm text-[var(--color-muted)]">{t("help")}</p>
          <div className="flex flex-col gap-1.5">
            <Label htmlFor="business-representative">{t("representativeName")}</Label>
            <Input
              id="business-representative"
              required
              maxLength={50}
              autoComplete="off"
              value={draft.representativeName}
              onChange={(event) => onChange({ ...draft, representativeName: event.target.value })}
            />
          </div>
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
