import { useConversationNews } from "@perfectory/ui/news";
import { saidKey, type TalkWays, useTakesBack, useTalk as useSharedTalk } from "@perfectory/ui/talk";
import { useTyped } from "@perfectory/ui/typing";
import { useQueryClient } from "@tanstack/react-query";

import { ApiError, type ConversationMessage, type ConversationMessages, type DawneerClient } from "../api/client";
import type { With } from "./talk";

const waysOf = (client: DawneerClient): TalkWays<ConversationMessage, ConversationMessages, With> => ({
  read: (id, query) => client.conversationMessages(id, query),
  send: (id, { key, text, quote }, photos) => client.sendMessage(id, key, text, quote?.number, photos),
  upload: async (id, photo) => (await client.uploadConversationPhoto(id, photo)).photo_id,
  lostPhotos: (error) => error instanceof ApiError && error.reason === "photo_not_ready",
  tellRead: (id, number) => client.readConversation(id, number),
  tellTyping: (id) => client.sayTyping(id),
  takeBack: (id, number) => client.takeBackMessage(id, number),
  shownIn: (act) => (act === "read" ? [["conversations"], ["deals"]] : [["conversations"]]),
});

/** One conversation as it goes on. `acts`: who looks is one who answers in it. */
export function useTalk(client: DawneerClient, id: string, acts: boolean) {
  const queries = useQueryClient();
  const [typed, hearTyping] = useTyped();
  const heard = useConversationNews(
    (...stream) => client.conversationNews(...stream),
    (changed) => {
      if (!changed || changed === id) void queries.invalidateQueries({ queryKey: saidKey(id) });
    },
    hearTyping,
  );
  const ways = waysOf(client);
  const { mutateAsync: takeBack } = useTakesBack(ways, id);
  // A person's words are gone when the screen closes.
  return { ...useSharedTalk(ways, id, { heard, typed, reads: acts, gcTime: 0 }), takeBack };
}
