/** @jsxImportSource @perfectory/ui */
"use client";

import type { Claim, NewClaim } from "@perfectory/platform/member";
import { Alert, Button, Checkbox, RadioCards, Stack, Text } from "@perfectory/ui";
import type { Sending } from "@perfectory/ui/send";
import { useTranslations } from "next-intl";
import { type Dispatch, type SetStateAction, useState } from "react";
import { PaperRefused, refusalOf } from "@/lib/api/refusal";
import { type BusinessValues, businessClaimOf, uploadPaper } from "@/lib/data/business";
import { useRefusal } from "@/lib/members/use-refusal";
import { Inquiry } from "../inquiry";
import { type AgentPaper, AgentPaperField } from "./agent-paper";
import { CertificatePaper } from "./certificate-paper";
import type { Certificate } from "./certificate-step";
import { StepPanel } from "./step-panel";

export type AgentFiles = Readonly<Partial<Record<AgentPaper, File | undefined>>>;
export const NO_FILES: AgentFiles = {};

/** 낼 인증: 적은 값과 서류, 또는 중개사무소의 번호와 대표자. */
export type Asked =
  | {
      readonly kind: "business";
      readonly values: BusinessValues;
      readonly certificate_id: string | null;
      readonly delegated: boolean;
      readonly files: AgentFiles;
    }
  | Extract<NewClaim, { kind: "brokerage" }>;
export type ClaimCall = Sending<Asked, Claim>;

/** 이미 올린 서류의 번호. 다시 낼 때 같은 파일을 또 올리지 않아요. */
const sent = new WeakMap<File, string>();
export async function paperIdOf(kind: AgentPaper, file: File): Promise<string> {
  const before = sent.get(file);
  if (before) return before;
  const { document_id } = await uploadPaper(kind, file, { stated: true });
  sent.set(file, document_id);
  return document_id;
}

/** 적은 값과 서류로 만든 인증. 서류는 회원이 진짜라고 확인한 뒤 낼 때 올려요. */
export async function businessClaim({
  values,
  certificate_id,
  delegated,
  files: { power_of_attorney, seal_certificate },
}: Extract<Asked, { kind: "business" }>): Promise<NewClaim> {
  return businessClaimOf(values, {
    ...(certificate_id && { certificate_id }),
    ...(delegated &&
      power_of_attorney &&
      seal_certificate && {
        delegated: {
          power_of_attorney_id: await paperIdOf("power_of_attorney", power_of_attorney),
          seal_certificate_id: await paperIdOf("seal_certificate", seal_certificate),
        },
      }),
  });
}

/** 대표 본인인지, 대표를 대신하는 직원인지. 직원이면 서류 두 장이 더 있어야 해요. */
export function PersonStep({
  values,
  certificate,
  delegated,
  onDelegated,
  files,
  onFiles,
  claim,
  onBack,
}: {
  readonly values: BusinessValues;
  readonly certificate: Certificate;
  readonly delegated: boolean | undefined;
  readonly onDelegated: (delegated: boolean) => void;
  readonly files: AgentFiles;
  readonly onFiles: Dispatch<SetStateAction<AgentFiles>>;
  readonly claim: ClaimCall;
  readonly onBack: () => void;
}): React.ReactElement {
  const t = useTranslations("business.who");
  const [stated, setStated] = useState(false);
  const paper = (kind: AgentPaper) => (
    <AgentPaperField
      kind={kind}
      file={files[kind]}
      error={claim.error}
      onPick={(file) => onFiles((now) => ({ ...now, [kind]: file }))}
    />
  );
  return (
    <StepPanel
      at={4}
      question={t("title")}
      onSubmit={() =>
        claim.send({
          kind: "business",
          values,
          certificate_id: certificate.id,
          delegated: delegated ?? false,
          files,
        })
      }
      note={claim.error && !(claim.error instanceof PaperRefused) && <NotSent of={claim.error} />}
      footer={
        <>
          <Button size="l" color="neutral" variant="weak" onPress={onBack}>
            {t("back")}
          </Button>
          <Button block size="l" type="submit" loading={claim.busy}>
            {t("submit")}
          </Button>
        </>
      }
      aside={{
        title: t("paper"),
        children: <CertificatePaper values={values} lit={["representative_name"]} />,
        narrow: "above",
      }}
    >
      <RadioCards
        label={t("title")}
        value={delegated === undefined ? undefined : delegated ? "agent" : "self"}
        onChange={(who) => onDelegated(who === "agent")}
        items={[
          { value: "self", label: t("self"), note: t("selfNote") },
          { value: "agent", label: t("agent"), note: t("agentNote") },
        ]}
        {...(delegated === undefined && { check: t("check") })}
      />
      {delegated && (
        <>
          <Stack gap="8">
            {paper("power_of_attorney")}
            {paper("seal_certificate")}
            <Text as="p" typography="caption" color="tertiary">
              {t("masked")}
            </Text>
          </Stack>
          <Statement stated={stated} onChange={setStated} />
        </>
      )}
    </StepPanel>
  );
}

/** 서류를 내기 전에 회원이 확인하는 글. 글이 바뀌면 `PAPER_STATEMENT` 의 판도 바뀌어요. */
export function Statement({
  stated,
  onChange,
}: {
  readonly stated: boolean;
  readonly onChange: (stated: boolean) => void;
}): React.ReactElement {
  const t = useTranslations("organization.paper");
  return (
    <Checkbox
      label={t("statement")}
      checked={stated}
      onChange={onChange}
      {...(!stated && { check: t("stateFirst") })}
    />
  );
}

/** 내지 못한 이유. 하루 한도는 사람이 닿지 않는 수라, 닿았다면 우리 잘못일 수 있어 문의할 곳도 보여요. */
export function NotSent({
  of: error,
  failed,
}: {
  readonly of: unknown;
  /** 이유를 모를 때 할 말. 없으면 인증하지 못했다는 말이에요. */
  readonly failed?: string;
}): React.ReactElement {
  const t = useTranslations("business");
  const refusal = useRefusal();
  return (
    <div role="alert">
      <Stack gap="8">
        <Alert color="red" icon="warning">
          {refusal(error, failed ?? t("failed"))}
        </Alert>
        {/^too_many_/.test(String(refusalOf(error).code)) && <Inquiry />}
      </Stack>
    </div>
  );
}
