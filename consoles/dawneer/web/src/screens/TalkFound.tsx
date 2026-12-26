/** @jsxImportSource @perfectory/ui */
import { formatTime } from "@perfectory/korean";
import { ChatBubbles, List, ListRow, Result, Stack, Text, TextButton } from "@perfectory/ui";
import { useQuery } from "@tanstack/react-query";
import { useState } from "react";

import type { ConversationMessage, DawneerClient } from "../api/client";
import { around, bubbles, quoted, talkRefusal } from "../lib/talk";
import { Failed } from "../parts/Failed";
import { TalkBox } from "../parts/TalkBox";

/** How many after the found one are read with it: half of a page. */
const AFTER = 25;

type Of = { client: DawneerClient; id: string; who: string };

/** The messages of a conversation that hold `words`, the newest first, and one of them among those around it. */
export function TalkFound({ words, ...of }: Of & { words: string }) {
  const { client, id, who } = of;
  const [opened, setOpened] = useState<ConversationMessage>();
  // Kept by this screen alone, as the conversation is.
  const found = useQuery({ queryKey: ["talk-found", id, words], queryFn: () => client.searchMessages(id, words), gcTime: 0 });
  if (found.isError) return <Failed title="글을 찾지 못했습니다" why={talkRefusal(found.error)} query={found} />;
  if (!found.data) return <Result title="찾는 중입니다" />;
  if (found.data.messages.length === 0) return <Result title="이 말이 든 글이 없습니다" />;
  if (opened) return <Around {...of} found={opened} onBack={() => setOpened(undefined)} />;
  return (
    <Stack gap="8">
      <Text role="status" typography="caption" color="tertiary">
        {found.data.more ? "새 글부터 50개만 보입니다. 더 자세한 말로 찾아 보세요." : `찾은 글 ${found.data.messages.length}개`}
      </Text>
      <TalkBox rows>
        <List>
          {found.data.messages.toReversed().map((message) => (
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
  );
}

function Around({ client, id, who, found, onBack }: Of & { found: ConversationMessage; onBack: () => void }) {
  const page = useQuery({
    queryKey: ["talk-around", id, found.number],
    queryFn: () => client.conversationMessages(id, { before: found.number + AFTER + 1 }),
    gcTime: 0,
  });
  return (
    <Stack gap="8">
      <Text typography="body-small">
        <TextButton onPress={onBack} back color="neutral">
          찾은 글
        </TextButton>
      </Text>
      {page.isError ? (
        <Failed title="앞뒤 글을 불러오지 못했습니다" why={talkRefusal(page.error)} query={page} />
      ) : page.data ? (
        <TalkBox>
          <ChatBubbles
            who={who}
            items={bubbles(
              page.data.messages,
              page.data.other_read,
              [],
              () => undefined,
              (photo, size) => client.conversationPhoto(id, photo, size),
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
      ) : (
        <Result title="불러오는 중입니다" />
      )}
    </Stack>
  );
}
