/** @jsxImportSource @perfectory/ui */
"use client";

import type {
  Conversation,
  ConversationMessage,
  ConversationReportReason,
} from "@perfectory/platform/member";
import {
  Button,
  type ChatBubble,
  Form,
  MultilineTextField,
  type PanelQuestion,
  RadioCards,
  Stack,
  toast,
} from "@perfectory/ui";
import { useState } from "react";
import { refusalOf } from "@/lib/api/refusal";
import { useReport, useUnsay } from "@/lib/data/talks";
import talksTalkWords from "@/lib/i18n/messages/talks-talk.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { wordOf } from "@/lib/i18n/word-of";

const useTranslations = translationsFrom(talksTalkWords);

const REASONS = [
  "fraud",
  "abuse",
  "advertising",
  "personal_data",
  "other",
] as const satisfies readonly ConversationReportReason[];
/** 회원 서비스가 받는 가장 긴 덧붙이는 말. */
const MEMO_MAX = 1000;
/** 이보다 오래된 글은 지울 수 없어요. */
const UNSAY_MS = 24 * 60 * 60_000;

/** 차단은 대화의 메뉴에 있는 그 일이에요. 차단할 수 없는 대화에는 없어요. */
type Block = { readonly label: string; readonly onPress: () => void } | undefined;
type Asked = { readonly to: "unsay" | "report" | "reported"; readonly number: number };

/** 글 하나에 할 수 있는 일: 상대의 글은 신고하고, 내가 쓴 글은 하루 안에 지워요. */
export function useActs(talk: Conversation, block: Block) {
  const t = useTranslations("talks.acts");
  const [asked, setAsked] = useState<Asked>();
  const onClose = () => setAsked(undefined);
  const unsay = useUnsay(talk.conversation_id);
  const failed = (error: unknown, of: "unsay" | "report") => {
    const why = `${of}.refused.${refusalOf(error).code}`;
    toast(wordOf(t, why) ?? t(`${of}.failed`), { done: false });
  };

  const actsOf = (said: ConversationMessage): NonNullable<ChatBubble["acts"]> => {
    const ask = (to: Asked["to"]) => () => setAsked({ to, number: said.number });
    if (!said.mine) {
      return [{ label: t("report.do"), icon: "flag", danger: true, onPress: ask("report") }];
    }
    const fresh = Date.now() - Date.parse(said.sent_at) < UNSAY_MS;
    // 약속에 답한 글은 지우는 대신 약속을 바꾸거나 취소해요.
    const answered = said.visit !== null && said.visit.step !== "proposed";
    return said.by_me && !said.unsent && fresh && !answered
      ? [{ label: t("unsay.do"), icon: "trash", danger: true, onPress: ask("unsay") }]
      : [];
  };

  const questions = ({ to, number }: Asked): PanelQuestion => {
    if (to === "report") {
      return {
        title: t("report.title"),
        description: t("report.what"),
        onClose,
        children: (
          <Report
            talk={talk.conversation_id}
            number={number}
            onDone={() => setAsked({ to: "reported", number })}
            onFail={(error) => failed(error, "report")}
          />
        ),
      };
    }
    if (to === "reported") {
      return {
        title: t("report.done"),
        description: t(block ? "report.doneOrBlock" : "report.doneWhat"),
        onClose,
        children: (
          <Stack gap="8">
            {block && (
              <Button
                block
                size="l"
                color="danger"
                variant="weak"
                onPress={() => {
                  onClose();
                  block.onPress();
                }}
              >
                {block.label}
              </Button>
            )}
            <Button block size="l" color="neutral" variant="weak" onPress={onClose}>
              {t("report.close")}
            </Button>
          </Stack>
        ),
      };
    }
    return {
      title: t("unsay.title"),
      description: t("unsay.what"),
      onClose,
      children: (
        <Button
          block
          size="l"
          color="danger"
          loading={unsay.isPending}
          onPress={() =>
            unsay.mutate(number, {
              onSuccess: () => toast(t("unsay.done")),
              onError: (error) => failed(error, "unsay"),
              onSettled: onClose,
            })
          }
        >
          {t("unsay.do")}
        </Button>
      ),
    };
  };
  return { actsOf, ask: asked && questions(asked) };
}

/** 이유 하나를 골라요. 맞는 이유가 없으면 적을 수 있지만, 적지 않아도 돼요. */
function Report({
  talk,
  number,
  onDone,
  onFail,
}: {
  readonly talk: string;
  readonly number: number;
  readonly onDone: () => void;
  readonly onFail: (error: unknown) => void;
}) {
  const t = useTranslations("talks.acts.report");
  const report = useReport(talk);
  const [reason, setReason] = useState<ConversationReportReason>();
  const [memo, setMemo] = useState("");
  const send = () => {
    if (!reason) return;
    const said = reason === "other" ? memo.trim() || null : null;
    report.mutate({ number, reason, memo: said }, { onSuccess: onDone, onError: onFail });
  };
  return (
    <Form onSubmit={send}>
      <Stack gap="16">
        <RadioCards
          label={t("title")}
          value={reason}
          onChange={setReason}
          items={REASONS.map((value) => ({
            value,
            label: t(`reason.${value}`),
            note: wordOf(t, `note.${value}`),
          }))}
          {...(!reason && { check: t("pick") })}
        />
        {reason === "other" && (
          <MultilineTextField
            label={t("memo")}
            help={t("memoHelp")}
            value={memo}
            onChange={setMemo}
            maxLength={MEMO_MAX}
          />
        )}
        <Button block size="l" type="submit" loading={report.isPending}>
          {t("do")}
        </Button>
      </Stack>
    </Form>
  );
}
