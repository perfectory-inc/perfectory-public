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
    (changed, _now, read) => {
      if (changed && changed !== id) return;
      // No message is new, and the screen does not show what its own side read.
      if (read?.mine) return;
      const queryKey = saidKey(id);
      // What is being read now may be from before.
      if (!read || queries.isFetching({ queryKey })) void queries.invalidateQueries({ queryKey });
      else queries.setQueryData<ConversationMessages>(queryKey, (had) => had && { ...had, other_read: read.number });
    },
    hearTyping,
  );
  const ways = waysOf(client);
  const { mutateAsync: takeBack } = useTakesBack(ways, id);
  // A person's words are gone when the screen closes.
  return { ...useSharedTalk(ways, id, { heard, typed, reads: acts, gcTime: 0 }), takeBack };
}
