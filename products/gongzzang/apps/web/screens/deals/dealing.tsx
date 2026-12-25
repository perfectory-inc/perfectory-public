/** @jsxImportSource @perfectory/ui */
"use client";

import type { DealNotice } from "@perfectory/platform/member";
import { myActionConsentTermsOptions } from "@perfectory/platform/member/query";
import { Alert, type PanelProps } from "@perfectory/ui";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useTranslations } from "next-intl";
import { type ReactNode, useState } from "react";
import { refusalOf } from "@/lib/api/refusal";
import { dealNoticeQuery } from "@/lib/data/deals";
import { answerTerms, chosenOf } from "@/lib/data/membership";
import { useMembership } from "../frame/member";
import { Agree } from "../gate/agree";
import { Failure } from "../gate/pieces";
import { useIdentityAgain } from "../me/identity-again";

const DEAL_TERMS = myActionConsentTermsOptions({ path: { action: "deal_request" } });

type Dealing = {
  /** 아직 묻지 않은 약관. 없으면 비어요. */
  readonly agree: ReactNode;
  /** 아직 본인인증하지 않았어요. 누르면 먼저 본인인증해요. */
  readonly unverified: boolean;
  readonly submit: () => void;
  readonly busy: boolean;
  /** 보내지 못한 이유. 없으면 null. */
  readonly refused: ReactNode;
  readonly ask: PanelProps["ask"];
};

/** 중개법인에 맡기는 일 하나: 본인인증과 동의를 먼저 받고, 회원이 본 요율의 판과 함께 보내요. */
export function useDealing<Sent>(
  { version }: DealNotice,
  send: (notice_version: number) => Promise<Sent>,
  onSent: (sent: Sent) => void,
): Dealing {
  const client = useQueryClient();
  const membership = useMembership();
  const terms = useQuery(DEAL_TERMS);
  const [on, onChange] = useState<ReadonlySet<string>>(new Set());
  const sending = useMutation({
    mutationFn: async () => {
      const agreed = terms.data ? chosenOf({ ...terms.data, offered: [] }, on) : [];
      if (agreed.length > 0) {
        await answerTerms(agreed.map((terms_id) => ({ terms_id, given: true })));
      }
      return send(version);
    },
    onSuccess: (sent) => {
      void client.invalidateQueries({ queryKey: DEAL_TERMS.queryKey });
      onSent(sent);
    },
    onError: (error) => {
      const { code } = refusalOf(error);
      if (code === "notice_changed") {
        void client.invalidateQueries({ queryKey: dealNoticeQuery().queryKey.slice(0, 1) });
      }
      if (code === "consent_required" || code === "consent_not_current") {
        void client.invalidateQueries({ queryKey: DEAL_TERMS.queryKey });
      }
    },
  });
  const identity = useIdentityAgain(sending.reset);
  const unverified =
    membership?.identity_verified === false || refusalOf(sending.error).code === "not_verified";
  const asked = terms.data?.required ?? [];
  const error = identity.error ?? (unverified ? null : sending.error);
  return {
    agree: terms.data && asked.length > 0 && (
      <Agree terms={{ ...terms.data, offered: [] }} on={on} onChange={onChange} />
    ),
    unverified,
    submit: () => (unverified ? identity.verify() : sending.isPending || sending.mutate()),
    // 무엇에 동의하는지 아직 모르면 보내지 않아요.
    busy: sending.isPending || sending.isSuccess || identity.busy || terms.isPending,
    refused: error ? <Refused of={error} /> : null,
    ask: identity.ask,
  };
}

/** 의뢰하지 못한 이유. 요율이 바뀐 것은 다시 보면 돼요. */
export function Refused({ of: error }: { readonly of: unknown }): React.ReactElement | null {
  const t = useTranslations("deals.refused");
  if (!error) return null;
  const { code } = refusalOf(error);
  if (typeof code !== "string" || !t.has(code)) return <Failure of={error} fallback={t("other")} />;
  const changed = code === "notice_changed" || code === "consent_required";
  return (
    <div role="alert">
      <Alert color={changed ? "yellow" : "red"} icon="warning">
        {t(code)}
      </Alert>
    </div>
  );
}
