/** @jsxImportSource @perfectory/ui */
import { formatTime } from "@perfectory/korean";
import { ChatBubbles, List, ListRow, Result, Stack, Text, TextButton } from "@perfectory/ui";
import { useState } from "react";

import type { ConversationMessage } from "@perfectory/platform/member";
import { around, bubbles, photoIn, quoted, talkUnread } from "../lib/talk";
import { TalkBox } from "../parts/TalkBox";
import { staffConversationMessagesOptions, staffSearchConversationOptions } from "@perfectory/platform/member/query";
import { useRead } from "@perfectory/ui/read";
import { Shown } from "../parts/Shown";

/** How many after the found one are read with it: half of a page. */
const AFTER = 25;

type Of = { id: string; who: string };

/** The messages of a conversation that hold `words`, the newest first, and one of them among those around it. */
export function TalkFound({ words, ...of }: Of & { words: string }) {
  const { id, who } = of;
  const [opened, setOpened] = useState<ConversationMessage>();
  // Kept by this screen alone, as the conversation is.
  const found = useRead({ ...staffSearchConversationOptions({ path: { conversation_id: id }, query: { q: words } }), gcTime: 0 });
  if (opened) return <Around {...of} found={opened} onBack={() => setOpened(undefined)} />;
  return (
    <Shown read={found} waiting="찾는 중" lost={{ title: "글을 찾지 못했습니다", why: talkUnread }}>
      {({ messages, more }) =>
        messages.length === 0 ? (
          <Result title="이 말이 든 글이 없습니다" />
        ) : (
          <Stack gap="8">
            <Text role="status" typography="caption" color="tertiary">
              {more ? "새 글부터 50개만 보입니다. 더 자세한 말로 찾아 보세요." : `찾은 글 ${messages.length}개`}
            </Text>
            <TalkBox rows>
              <List>
                {messages.toReversed().map((message) => (
                  <ListRow
                    key={message.number}
                    title={around(message.text, words)}
                    note={`${quoted(message, who).who} · ${formatTime(message.sent_at)}`}
                    onPress={() => setOpened(message)}
                  />
                ))}
              </List>
            </TalkBox>
          </Stack>
        )
      }
    </Shown>
  );
}

function Around({ id, who, found, onBack }: Of & { found: ConversationMessage; onBack: () => void }) {
  const page = useRead({
    ...staffConversationMessagesOptions({ path: { conversation_id: id }, query: { before: found.number + AFTER + 1 } }),
    gcTime: 0,
  });
  return (
    <Stack gap="8">
      <Text typography="body-small">
        <TextButton onPress={onBack} back color="neutral">
          찾은 글
        </TextButton>
      </Text>
      <Shown read={page} waiting="글을 불러오는 중" lost={{ title: "앞뒤 글을 불러오지 못했습니다", why: talkUnread }}>
        {({ messages, other_read }) => (
          <TalkBox>
            <ChatBubbles
              who={who}
              items={bubbles(
                messages.map((said) => ({ id: String(said.number), said })),
                other_read,
                photoIn("conversations", id),
                { actsOf: () => [], cardOf: () => undefined, who },
              )}
              onResend={() => {}}
              found={String(found.number)}
              about={
                <Text typography="caption" color="tertiary">
                  {`찾은 글: ${quoted(found, who).who} · ${formatTime(found.sent_at)}`}
                </Text>
              }
            />
          </TalkBox>
        )}
      </Shown>
    </Stack>
  );
}
