/** @jsxImportSource @perfectory/ui */
import { Alert, ChatBubbles, MultilineTextField, Result, SearchField, Text } from "@perfectory/ui";
import { useState } from "react";

import type { DawneerClient } from "../api/client";
import { ActDialog } from "../components/ConfirmAction";
import { bubbles, mayTakeBack, type Quoted, quoted, SHUT, talkRefusal, talkRefused } from "../lib/talk";
import { useTalk } from "../lib/useTalk";
import { Failed } from "../parts/Failed";
import { TalkBox } from "../parts/TalkBox";
import { Section } from "./Section";
import { TalkFound } from "./TalkFound";
import { useSaved } from "./TalkSaved";
import { useVisits } from "./TalkVisits";

/** A conversation and, for who `acts`, the field that writes in it. */
export function Talk({
  client,
  id,
  title,
  who,
  acts,
}: {
  client: DawneerClient;
  id: string;
  title: string;
  who: string;
  acts: boolean;
}) {
  const { talk, messages, outgoing, idOf, earlier, send, resend, takeBack } = useTalk(client, id, acts);
  const [text, setText] = useState("");
  const [asked, setAsked] = useState<number>();
  const [answered, setAnswers] = useState<Quoted>();
  // One taken back meanwhile can no longer be answered, and what it said goes from here too.
  const answers = messages.some(({ number, unsent }) => unsent && number === answered?.number) ? undefined : answered;
  const [words, setWords] = useState("");
  const refused = talk.error && talkRefused(talk.error);
  const state = talk.data?.state;
  const writes = acts && state === "open";
  const visits = useVisits(client, id, talk.data?.visits ?? [], messages, writes, talk.refetch);
  const saved = useSaved(client, (said) => setText((now) => (now ? `${now}\n${said}` : said)));
  return (
    <Section title={title} note="회원에게는 중개법인 이름과 답한 사람의 이름이 보입니다. 대화를 볼 때마다 누가 보았는지 기록이 남습니다.">
      {refused ? (
        <Text typography="body-small" color="tertiary">
          {refused}
        </Text>
      ) : talk.data ? (
        <>
          <SearchField label="이 대화에서 찾기" value={words} onSearch={setWords} />
          {words ? (
            <TalkFound key={words} client={client} id={id} who={who} words={words} />
          ) : (
            <TalkBox>
              <ChatBubbles
                who={who}
                items={bubbles(
                  messages,
                  talk.data.otherRead,
                  outgoing,
                  idOf,
                  (photo, size) => client.conversationPhoto(id, photo, size),
                  {
                    actsOf: (message) => [
                      ...(writes && !message.unsent
                        ? [{ label: "답장", icon: "reply" as const, onPress: () => setAnswers(quoted(message, who)) }]
                        : []),
                      ...(acts && mayTakeBack(message)
                        ? [{ label: "지우기", icon: "trash" as const, danger: true, onPress: () => setAsked(message.number) }]
                        : []),
                    ],
                    cardOf: visits.cardOf,
                    who,
                  },
                )}
                onResend={resend}
                earlier={earlier}
                about={visits.ahead}
                none="아직 주고받은 글이 없습니다."
              />
            </TalkBox>
          )}
          {visits.dialogs}
          {writes && saved.dialog}
          <ActDialog
            open={asked !== undefined}
            onClose={() => setAsked(undefined)}
            title="이 글을 지울까요?"
            confirm="지우기"
            danger
            effects={[
              "상대에게도 보이지 않습니다. 되돌릴 수 없습니다.",
              "지운 글도 30일 동안은 상대가 신고하면 직원이 볼 수 있습니다.",
              messages.find(({ number }) => number === asked)?.visit && "이 글로 제안한 방문 약속도 취소됩니다.",
            ].filter(Boolean)}
            onConfirm={async () => asked !== undefined && takeBack(asked)}
            refusal={talkRefusal}
          />
          {talk.isError && (
            <Text role="alert" typography="body-small" color="danger">
              새 글을 읽지 못했습니다. 잠시 뒤 저절로 다시 읽습니다.
            </Text>
          )}
          {state && state !== "open" ? (
            <Alert>{SHUT[state]}</Alert>
          ) : (
            acts && (
              <MultilineTextField
                label="보낼 글"
                value={text}
                onChange={setText}
                maxLength={5000}
                more={[...visits.more, ...saved.more]}
                quote={answers && { ...answers, onRemove: () => setAnswers(undefined) }}
                onSend={() => {
                  send(text.trim(), answers);
                  setText("");
                  setAnswers(undefined);
                  setWords("");
                }}
              />
            )
          )}
        </>
      ) : talk.isError ? (
        <Failed title="대화를 불러오지 못했습니다" why={talkRefusal(talk.error)} query={talk} />
      ) : (
        <Result title="불러오는 중입니다" />
      )}
    </Section>
  );
}
