/** @jsxImportSource @perfectory/ui */
"use client";

import {
  Alert,
  Button,
  Form,
  List,
  ListRow,
  Panel,
  type PanelProps,
  PanelSection,
} from "@perfectory/ui";
import type { ReactNode } from "react";
import dealsAskWords from "@/lib/i18n/messages/deals-ask.ko.json";
import sellWords from "@/lib/i18n/messages/sell.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { AskingBoard } from "../sell/asking-board";

const useTranslations = translationsFrom(dealsAskWords, sellWords);

/** 의뢰에 적는 말의 길이. */
export const NOTE_MAX = 500;

/** 물음 하나와, 적은 답. */
export type Question<Id extends string> = {
  readonly id: Id;
  /** 적은 것들의 목록에서 부르는 이름. */
  readonly name: string;
  readonly title: string;
  readonly description?: string;
  readonly body: ReactNode;
  readonly said: string;
  readonly note?: string;
  /** 안 적어도 넘어가요. */
  readonly spare?: boolean;
  /** 이제 못 바꿔요: 목록에만 보이고 묻지 않아요. */
  readonly fixed?: boolean;
};

const CHECK = "check";
/** 지금 묻는 것. `fixing` 이면 답하고 확인으로 돌아가요. */
export type At<Id extends string> = {
  readonly id: Id | typeof CHECK;
  readonly fixing: boolean;
};

/** 할 말에 연락처가 있어 남기지 않았다고 말해요. */
export function Dropped() {
  return <Alert>{useTranslations("deals.flow.note")("dropped")}</Alert>;
}

/** 적다가 만 의뢰에 답한 것들. */
export const SaidSoFar = <Id extends string>({
  questions,
  on,
}: {
  readonly questions: readonly Question<Id>[];
  readonly on: At<Id>;
}): React.ReactElement => {
  const now = questions.findIndex(({ id }) => id === on.id);
  const done = on.fixing || now < 0 ? questions : questions.slice(0, now);
  return (
    <List>
      {done.flatMap(({ id, name, said, note }) =>
        said ? <ListRow key={id} name={name} title={said} {...(note && { note })} /> : [],
      )}
    </List>
  );
};

/** 이어서 의뢰할지 묻는 말. */
export function useLeftWords() {
  const t = useTranslations("deals.flow.left");
  return { title: t("title"), what: t("what"), go: t("go"), new: t("new") };
}

/** 적은 답의 목록. 누르면 그 물음으로 돌아가요. */
function Said<Id extends string>({
  questions,
  at,
  onAt,
}: {
  readonly questions: readonly Question<Id>[];
  readonly at: At<Id>;
  readonly onAt: (at: At<Id>) => void;
}) {
  const t = useTranslations("deals.flow");
  const checking = at.id === CHECK;
  const now = questions.findIndex(({ id }) => id === at.id);
  return (
    <List>
      {questions.map(({ id, name, said, note, fixed }, index) => {
        const current = index === now;
        const later = !checking && !at.fixing && index > now;
        if (later || current) {
          return (
            <ListRow
              key={id}
              name={name}
              title={later ? "" : said}
              empty={later || !said}
              current={current}
              {...(current && note && { note })}
            />
          );
        }
        return (
          <ListRow
            key={id}
            name={name}
            title={said || t("nothing")}
            empty={!said}
            {...(note && { note })}
            {...(!fixed && { onPress: () => onAt({ id, fixing: checking || at.fixing }) })}
          />
        );
      })}
    </List>
  );
}

/** 다음으로 가는 단추의 말. */
const wordOf = ({ spare, said }: Question<string>, fixing: boolean) =>
  fixing ? "fixed" : spare && !said ? "skip" : "next";

const Back = ({ onPress }: { readonly onPress: () => void }) => {
  const t = useTranslations("sell.go");
  return (
    <Button size="l" color="neutral" variant="weak" onPress={onPress}>
      {t("back")}
    </Button>
  );
};

/** 물음을 하나씩 묻고, 적은 답을 옆에 쌓고, 마지막에 모두 보이며 보내는 판. */
export function Flow<Id extends string>({
  title: name,
  way,
  questions,
  at,
  onAt,
  onMap = false,
  reset,
  check,
  submit,
  onSubmit,
  busy,
  ask,
}: {
  readonly title: string;
  readonly way: { readonly onBack?: () => void; readonly onClose?: () => void };
  readonly questions: readonly Question<Id>[];
  readonly at: At<Id>;
  readonly onAt: (at: At<Id>) => void;
  /** 지금 물음은 지도에서 땅을 눌러 답해요. */
  readonly onMap?: boolean;
  readonly reset?: string;
  readonly check: {
    readonly title: string;
    readonly description: string;
    readonly body: ReactNode;
    /** 단추 위의 한 줄: 돈, 또는 보내지 못한 이유. */
    readonly note: ReactNode;
  };
  readonly submit: string;
  readonly onSubmit: () => void;
  readonly busy: boolean;
  readonly ask: PanelProps["ask"];
}): React.ReactElement {
  const t = useTranslations("deals.flow");
  const go = useTranslations("sell.go");
  const steps = questions.filter(({ fixed }) => !fixed);
  const index = steps.findIndex(({ id }) => id === at.id);
  const now = steps[index];
  const { fixing } = at;
  const { title, description, body } = now ?? check;
  const place = now ? index : steps.length;
  const before = steps[place - 1];
  const next = () => onAt({ id: (!fixing && steps[index + 1]?.id) || CHECK, fixing: false });
  return (
    <AskingBoard onMap={onMap} {...(reset !== undefined && { reset })}>
      <Form onSubmit={now ? next : onSubmit}>
        <Panel
          title={name}
          {...way}
          progress={{ at: place + 1, of: steps.length + 1 }}
          note={!now && check.note}
          ask={ask}
          footer={
            <>
              {before && !fixing && <Back onPress={() => onAt({ id: before.id, fixing: false })} />}
              <Button block size="l" type="submit" loading={!now && busy}>
                {now ? go(wordOf(now, fixing)) : submit}
              </Button>
            </>
          }
          // 주소를 고를 때는 오른쪽을 비워 지도에서 땅을 누를 수 있어요.
          {...(!onMap && {
            aside: {
              title: t(now ? "soFar" : "all"),
              narrow: now ? ("none" as const) : ("below" as const),
              items: [
                {
                  id: "said",
                  children: <Said questions={questions} at={at} onAt={onAt} />,
                },
              ],
            },
          })}
        >
          <PanelSection
            key={at.id}
            look="question"
            title={title}
            {...(description && { description })}
          >
            {body}
          </PanelSection>
        </Panel>
      </Form>
    </AskingBoard>
  );
}
