/** @jsxImportSource @perfectory/ui */
import { Alert, Card, ChatBubbles, MultilineTextField, Result, Stack, Text } from "@perfectory/ui";
import { useState } from "react";

import type { DawneerClient } from "../api/client";
import { bubbles, SHUT, talkRefusal, talkRefused } from "../lib/talk";
import { useTalk } from "../lib/useTalk";
import { Failed } from "../parts/Failed";
import { TalkBox } from "../parts/TalkBox";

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
  const { talk, messages, outgoing, idOf, earlier, send, resend } = useTalk(client, id, acts);
  const [text, setText] = useState("");
  const refused = talk.error && talkRefused(talk.error);
  const state = talk.data?.state;
  return (
    <Card gap="12">
      <Stack gap="4">
        <Text as="h2" typography="body" strong>
          {title}
        </Text>
        <Text typography="caption" color="tertiary">
          상대에게는 중개법인의 이름이 보입니다. 대화를 볼 때마다 누가 보았는지 기록이 남습니다.
        </Text>
      </Stack>
      {refused ? (
        <Text typography="body-small" color="tertiary">
          {refused}
        </Text>
      ) : talk.data ? (
        <>
          <TalkBox>
            <ChatBubbles
              who={who}
              items={bubbles(messages, talk.data.otherRead, outgoing, idOf)}
              onResend={resend}
              earlier={earlier}
              none="아직 주고받은 글이 없습니다."
            />
          </TalkBox>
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
                onSend={() => {
                  send(text.trim());
                  setText("");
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
    </Card>
  );
}
