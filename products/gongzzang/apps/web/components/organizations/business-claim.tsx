"use client";

import { Badge, Button, FileUpload } from "@gongzzang/ui";
import { useMutation, useQuery } from "@tanstack/react-query";
import { useTranslations } from "next-intl";
import { useEffect, useState } from "react";

import { useRefusal } from "@/components/members/refused";
import { BusinessForm } from "@/components/organizations/business-form";
import { UploadInquiry } from "@/components/organizations/paper-upload";
import { usePhotoAccept } from "@/lib/media/heic";
import {
  DOCUMENT_ACCEPT,
  fetchDocument,
  isBeingRead,
  type MyDocument,
  ORGANIZATIONS_QUERY_KEY,
  uploadDocument,
} from "@/lib/members/organizations";

/** 읽는 동안 다시 묻는 간격. 보통 몇 초면 끝나요. */
const READING_REFETCH_MS = 1_500;
/** 이보다 오래 걸리면 직접 적으라고 권해요. */
const SLOW_AFTER_MS = 20_000;
/** 이 화면을 나갔다 와도 올린 등록증을 이어 봐요. 이 탭을 닫으면 잊어요. */
const UPLOADED_KEY = "gongzzang:business-certificate";

/** 사업자 인증 신청: 등록증을 올리면 읽은 값을 확인하고, 없으면 직접 적어요. */
export function BusinessClaim({
  onAccepted,
}: {
  readonly onAccepted: () => void;
}): React.ReactElement {
  const t = useTranslations("organization.certificate");
  const refusal = useRefusal();
  const accept = usePhotoAccept(DOCUMENT_ACCEPT);
  const [certificateId, setCertificateId] = useState(() => sessionStorage.getItem(UPLOADED_KEY));
  const [byHand, setByHand] = useState(false);

  const upload = useMutation({
    mutationFn: (file: File) => uploadDocument("business_certificate", file),
    onSuccess: ({ document_id }) => {
      sessionStorage.setItem(UPLOADED_KEY, document_id);
      setCertificateId(document_id);
      setByHand(false);
    },
    // A photo not taken never stops a claim: the fields open to be written by hand.
    onError: () => setByHand(true),
  });
  const document = useQuery({
    queryKey: [...ORGANIZATIONS_QUERY_KEY, "document", certificateId],
    queryFn: () => fetchDocument(certificateId ?? ""),
    enabled: certificateId !== null,
    refetchInterval: (query) =>
      query.state.data && isBeingRead(query.state.data) ? READING_REFETCH_MS : false,
  });

  const read = document.data;
  const stage = stageOf(byHand, upload.isPending || document.isLoading, read);
  const pick = (label: string, variant: "primary" | "link") => (
    <FileUpload
      variant={variant}
      className={variant === "link" ? "px-0" : "h-12 self-stretch"}
      accept={accept}
      onFiles={([file]) => file && upload.mutate(file)}
    >
      {label}
    </FileUpload>
  );
  const write = (label: string, variant: "secondary" | "link") => (
    <Button type="button" variant={variant} className="h-12" onClick={() => setByHand(true)}>
      {label}
    </Button>
  );

  switch (stage) {
    case "start":
      return (
        <div className="flex flex-col gap-3">
          <p className="text-sm text-muted">{t("fills")}</p>
          {pick(t("upload"), "primary")}
          {write(t("byHand"), "link")}
        </div>
      );
    case "reading":
      return (
        <div className="flex flex-col gap-3">
          <BeingRead />
          {write(t("byHandNow"), "link")}
        </div>
      );
    case "failed":
      return (
        <div className="flex flex-col gap-3 rounded-md border border-hairline p-4">
          <CertificateHead badge="failed" />
          <p role="alert" className="text-sm text-body">
            {t(`failed.${read?.reason ?? "no_answer"}`)}
          </p>
          {pick(t("retake"), "primary")}
          {write(t("write"), "secondary")}
        </div>
      );
    case "form":
      return (
        <div className="flex flex-col gap-4">
          {upload.isError && (
            <p role="status" className="text-sm text-muted">
              {refusal(upload.error, t("error"))}
            </p>
          )}
          <UploadInquiry error={upload.error} />
          <BusinessForm
            key={byHand ? "by-hand" : certificateId}
            certificateId={read ? read.document_id : null}
            reading={byHand ? null : (read?.certificate ?? null)}
            onAccepted={() => {
              sessionStorage.removeItem(UPLOADED_KEY);
              setCertificateId(null);
              setByHand(false);
              onAccepted();
            }}
          />
          {pick(t(read ? "again" : "upload"), "link")}
        </div>
      );
  }
}

/** 지금 보일 것. 올린 등록증을 찾지 못하면(지워졌거나 다른 회원의 것) 처음으로 돌아가요. */
function stageOf(
  byHand: boolean,
  loading: boolean,
  read: MyDocument | undefined,
): "start" | "reading" | "failed" | "form" {
  if (byHand) return "form";
  if (loading || (read && isBeingRead(read))) return "reading";
  if (!read) return "start";
  return read.certificate ? "form" : "failed";
}

function CertificateHead({ badge }: { readonly badge: "reading" | "failed" }): React.ReactElement {
  const t = useTranslations("organization.certificate");
  return (
    <div className="flex items-center justify-between gap-3">
      <h3 className="font-semibold text-ink">{t("name")}</h3>
      <Badge variant={badge === "reading" ? "waiting" : "refused"}>{t(`badge.${badge}`)}</Badge>
    </div>
  );
}

/** 읽는 동안. 오래 걸리면 직접 적으면 된다고 말해요. */
function BeingRead(): React.ReactElement {
  const t = useTranslations("organization.certificate");
  const [slow, setSlow] = useState(false);
  useEffect(() => {
    const timer = window.setTimeout(() => setSlow(true), SLOW_AFTER_MS);
    return () => window.clearTimeout(timer);
  }, []);
  return (
    <div className="flex flex-col gap-3 rounded-md border border-hairline p-4">
      <CertificateHead badge="reading" />
      <div
        role="progressbar"
        aria-label={t("reading")}
        className="h-1 animate-pulse rounded-full bg-primary"
      />
      <p role="status" className="text-sm text-body">
        {t(slow ? "slow" : "soon")}
      </p>
    </div>
  );
}
