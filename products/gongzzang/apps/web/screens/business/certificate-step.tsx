/** @jsxImportSource @perfectory/ui */
"use client";

import type { CertificateReading, MyDocument } from "@perfectory/platform/member";
import { Alert, Button, List, ListRow } from "@perfectory/ui";
import { type Lost, useRead } from "@perfectory/ui/read";
import { useTranslations } from "next-intl";
import { useEffect, useState } from "react";
import { refusalOf } from "@/lib/api/refusal";
import { isBeingRead, paperOptions, uploadPaper } from "@/lib/data/business";
import { useRefusal } from "@/lib/members/use-refusal";
import { useSend } from "@/lib/send";
import { useMembership } from "../frame/member";
import { Failed } from "../frame/read-panel";
import { Inquiry } from "../inquiry";
import { CertificatePaper } from "./certificate-paper";
import { PaperUpload } from "./paper-upload";
import { StepPanel } from "./step-panel";

/** 이보다 오래 걸리면 직접 적으라고 권해요. */
const SLOW_AFTER_MS = 20_000;
/** 이 화면을 나갔다 와도 올린 등록증을 이어 봐요. 이 탭을 닫으면 잊어요. */
const UPLOADED_KEY = "gongzzang:business-certificate";

export type Certificate = ReturnType<typeof useCertificate>;

/** 올린 사업자등록증 한 장과 거기서 읽은 값. */
export function useCertificate() {
  const [id, setId] = useState(() => sessionStorage.getItem(UPLOADED_KEY));
  const upload = useSend({
    shows: "after",
    tells: "apart",
    send: (file: File) => uploadPaper("business_certificate", file),
  });
  const took = ({ document_id }: { readonly document_id: string }) => {
    sessionStorage.setItem(UPLOADED_KEY, document_id);
    setId(document_id);
  };
  const uploaded = useRead(id === null ? null : paperOptions(id)).match<{
    readonly paper?: MyDocument | null | undefined;
    readonly busy?: true;
    readonly lost?: Lost;
  }>({
    waiting: () => ({ busy: true }),
    lost: (lost) => ({ lost }),
    read: (paper) => ({ paper }),
  });
  const { paper, lost } = uploaded;
  return {
    /** 인증과 함께 낼 등록증의 번호. */
    id: paper ? paper.document_id : null,
    /** 올린 등록증을 불러오지 못했어요. */
    lost,
    /** 새로 고르는 동안과 고른 파일이 열리지 않은 뒤에는 `undefined`: 앞서 올리지 못한 이유를 지워요. */
    upload: (file: File | undefined) =>
      file ? upload.send(file, { done: took }) : upload.forget(),
    uploadError: upload.error,
    /** 올리거나 읽는 중. */
    busy: upload.busy || uploaded.busy || (!!paper && isBeingRead(paper)),
    reading: paper?.certificate ?? null,
    /** 다 읽었지만 값을 얻지 못했어요. */
    unread:
      paper && !isBeingRead(paper) && !paper.certificate ? (paper.reason ?? "no_answer") : null,
    /** 냈으니 다음 인증에서는 새로 올려요. */
    forget: () => sessionStorage.removeItem(UPLOADED_KEY),
  };
}

/** 등록증을 올리면 칸을 저희가 채워요. 사진이 없거나 읽지 못하면 직접 적어요. */
export function CertificateStep({
  certificate: { id, lost, upload, uploadError, busy, reading, unread },
  taken,
  onRead,
  onByHand,
  onBack,
}: {
  readonly certificate: Certificate;
  /** 이미 칸을 채운 등록증: 「이전」으로 돌아온 사람을 다시 앞으로 보내지 않아요. */
  readonly taken: string | null;
  /** 새로 읽은 등록증. */
  readonly onRead: (reading: CertificateReading) => void;
  readonly onByHand: () => void;
  readonly onBack?: () => void;
}): React.ReactElement {
  const t = useTranslations("business.certificate");
  const refusal = useRefusal();
  const most = useMembership()?.claim_papers.max_bytes;
  useEffect(() => {
    if (reading && id !== taken) onRead(reading);
  }, [reading, id, taken, onRead]);

  const pick = (label: string) => (
    <PaperUpload
      icon="camera"
      label={label}
      help={t("help", { size: most ? most / 1024 ** 2 : "none" })}
      {...(taken && { done: t("uploaded") })}
      onPick={upload}
    />
  );
  const byHand = (label: string) => (
    <Button block size="l" color="neutral" variant="weak" onPress={onByHand}>
      {label}
    </Button>
  );
  if (busy) return <BeingRead footer={byHand(t("byHandNow"))} />;
  if (lost) {
    return (
      <StepPanel at={2} question={t("reading.paper")} footer={byHand(t("write"))}>
        <Failed lost={lost} />
      </StepPanel>
    );
  }
  const paper = <CertificatePaper values={null} />;
  if (unread) {
    return (
      <StepPanel
        at={2}
        question={t(`unread.${unread}.title`)}
        description={t(`unread.${unread}.what`)}
        asset={{ icon: "warning", color: "red" }}
        aside={{ title: t("like"), children: paper, narrow: "none" }}
        footer={byHand(t("write"))}
      >
        {pick(t("another"))}
      </StepPanel>
    );
  }
  return (
    <StepPanel
      at={2}
      question={t("title")}
      description={t("what")}
      aside={{ title: t("like"), children: paper, narrow: "none" }}
      footer={
        <>
          {onBack && (
            <Button size="l" color="neutral" variant="weak" onPress={onBack}>
              {t("back")}
            </Button>
          )}
          {byHand(t(taken ? "continue" : "byHand"))}
        </>
      }
    >
      {pick(t("name"))}
      {uploadError && (
        <div role="alert">
          <Alert color="red" icon="warning">
            {refusal(uploadError, t("uploadFailed"))}
          </Alert>
        </div>
      )}
      {refusalOf(uploadError).code === "too_many_uploads" && <Inquiry />}
      <List look="plain">
        <ListRow icon="check" title={t("tip.full")} />
        <ListRow icon="check" title={t("tip.clear")} />
        <ListRow icon="check" title={t("tip.pdf")} note={t("tip.pdfNote")} />
      </List>
    </StepPanel>
  );
}

/** 읽는 동안. 오래 걸리면 직접 적으면 된다고 말해요. */
function BeingRead({ footer }: { readonly footer: React.ReactNode }): React.ReactElement {
  const t = useTranslations("business.certificate.reading");
  const [slow, setSlow] = useState(false);
  useEffect(() => {
    const timer = window.setTimeout(() => setSlow(true), SLOW_AFTER_MS);
    return () => window.clearTimeout(timer);
  }, []);
  return (
    <StepPanel
      at={2}
      question={t("title")}
      description={t(slow ? "slow" : "soon")}
      aside={{
        title: t("paper"),
        children: <CertificatePaper values={null} reading />,
        narrow: "below",
      }}
      footer={footer}
    >
      <List look="plain">
        <ListRow icon="check" title={t("next")} />
      </List>
    </StepPanel>
  );
}
