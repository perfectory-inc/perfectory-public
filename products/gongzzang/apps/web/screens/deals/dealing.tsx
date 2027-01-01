/** @jsxImportSource @perfectory/ui */
"use client";

import type { ConsentAction, DealNotice } from "@perfectory/platform/member";
import { myActionConsentTermsOptions } from "@perfectory/platform/member/query";
import type { PanelProps } from "@perfectory/ui";
import { isWaiting, useRead } from "@perfectory/ui/read";
import type { Once } from "@perfectory/ui/send";
import { useQueryClient } from "@tanstack/react-query";
import { type ReactNode, useState } from "react";
import { refusalOf } from "@/lib/api/refusal";
import { dealNoticeQuery } from "@/lib/data/deals";
import { answerTerms, chosenOf } from "@/lib/data/membership";
import { useSend } from "@/lib/send";
import { useMembership } from "../frame/member";
import { Failed } from "../frame/read-panel";
import { Agree } from "../gate/agree";
import { useIdentityAgain } from "../me/identity-again";
import { Refused } from "./refused";

const DEAL_TERMS = myActionConsentTermsOptions({ path: { action: "deal_request" } });

type Dealing = {
  /** 아직 묻지 않은 약관. 없으면 비고, 못 읽었으면 그렇다는 말이에요. */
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
export function useDealing<What, Sent>(
  { version }: DealNotice,
  what: What,
  /** `once` 는 `what` 과 요율이 같은 동안 같아서, 답을 못 받아 다시 보내도 의뢰는 하나예요. */
  send: (what: What, notice_version: number, once: Once) => Promise<Sent>,
  onSent: (sent: Sent) => void,
): Dealing {
  const client = useQueryClient();
  const membership = useMembership();
  const terms = useRead(DEAL_TERMS);
  const [on, onChange] = useState<ReadonlySet<string>>(new Set());
  const sending = useSend({
    shows: "after",
    leaves: true,
    tells: "apart",
    send: async (
      { asked, what, version }: { asked: ConsentAction; what: What; version: number },
      once,
    ) => {
      const agreed = chosenOf({ ...asked, offered: [] }, on);
      if (agreed.length > 0) {
        await answerTerms(agreed.map((terms_id) => ({ terms_id, given: true })));
      }
      return send(what, version, once);
    },
    done: (sent) => {
      void client.invalidateQueries({ queryKey: DEAL_TERMS.queryKey });
      onSent(sent);
    },
    refused: (error) => {
      const { code } = refusalOf(error);
      if (code === "notice_changed") {
        void client.invalidateQueries({ queryKey: dealNoticeQuery().queryKey.slice(0, 1) });
      }
      if (code === "consent_required" || code === "consent_not_current") {
        void client.invalidateQueries({ queryKey: DEAL_TERMS.queryKey });
      }
    },
  });
  const identity = useIdentityAgain(sending.forget);
  const unverified =
    membership?.identity_verified === false || refusalOf(sending.error).code === "not_verified";
  const error = identity.error ?? (unverified ? null : sending.error);
  return {
    agree: terms.match<ReactNode>({
      waiting: () => null,
      lost: (lost) => <Failed lost={lost} />,
      read: (asked) =>
        asked.required.length > 0 && (
          <Agree terms={{ ...asked, offered: [] }} on={on} onChange={onChange} />
        ),
    }),
    unverified,
    // 무엇에 동의하는지 아직 모르면 보내지 않아요.
    submit: unverified
      ? identity.verify
      : terms.match<() => void>({
          waiting: () => () => {},
          lost: ({ again }) => again,
          read: (asked) => () => sending.send({ asked, what, version }),
        }),
    busy: sending.busy || identity.busy || isWaiting(terms),
    refused: error ? <Refused of={error} /> : null,
    ask: identity.ask,
  };
}
