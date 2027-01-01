import { useConversationNews } from "@perfectory/ui/news";
import { saidKey, type TalkWays, useTalk as useSharedTalk, useTookBack } from "@perfectory/ui/talk";
import { useTyped } from "@perfectory/ui/typing";
import { useQueryClient } from "@tanstack/react-query";

import { PlatformError, RELAY_BASE } from "@perfectory/platform";
import { type ConversationMessage, type ConversationMessages, staffConversationMessages, staffReadConversation, staffSayTyping, staffSendMessage, staffUnsendMessage, staffUploadConversationPhoto } from "@perfectory/platform/member";
import { act } from "./send";
import type { With } from "./talk";

const at = (conversation_id: string) => ({ path: { conversation_id } });

const WAYS: TalkWays<ConversationMessage, ConversationMessages, With> = {
  read: async (id, query, signal) => (await staffConversationMessages({ ...at(id), query, ...(signal && { signal }) })).data,
  send: async (id, { key, text, quote }, photo_ids) =>
    (
      await staffSendMessage({
        ...at(id),
        body: { text, photo_ids, ...(quote && { reply_to: quote.number }) },
        headers: { "Idempotency-Key": key },
      })
    ).data,
  upload: async (id, photo) => (await staffUploadConversationPhoto({ ...at(id), body: photo })).data.photo_id,
  lostPhotos: (error) => error instanceof PlatformError && error.code === "photo_not_ready",
  tellRead: (id, number) => staffReadConversation({ ...at(id), body: { number } }),
  tellTyping: (id) => staffSayTyping(at(id)),
  shownIn: (act) => [[{ _id: "staffConversations" }], ...(act === "read" ? [[{ _id: "staffDealRequests" }]] : [])],
};

/** What tells a screen that conversations change (`text/event-stream`), `since` a query of what it heard to. */
export const talkNews = (since: string, signal: AbortSignal): Promise<Response> => fetch(`${RELAY_BASE}/v1/staff/stream${since}`, { signal });

/** One conversation as it goes on. `acts`: who looks is one who answers in it. */
export function useTalk(id: string, acts: boolean) {
  const queries = useQueryClient();
  const [typed, hearTyping] = useTyped();
  const heard = useConversationNews(
    talkNews,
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
  const { done, reread } = useTookBack(WAYS, id);
  const takeBack = (number: number) =>
    act(staffUnsendMessage, { path: { conversation_id: id, number } }, { done: () => done(number), reread });
  // A person's words are gone when the screen closes.
  return { ...useSharedTalk(WAYS, id, { heard, typed, reads: acts, gcTime: 0 }), takeBack };
}
