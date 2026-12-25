"use client";

import { PlatformError } from "@perfectory/platform";
import {
  blockConversation,
  type Conversation,
  type ConversationMessage,
  type ConversationMessages,
  closeConversation,
  myConversation,
  myConversationMessages,
  myConversations,
  type NewConversationReport,
  readConversation,
  reopenConversation,
  reportMessage,
  sendMessage,
  unblockConversation,
  unsendMessage,
} from "@perfectory/platform/member";
import { unreadNotificationsQueryKey } from "@perfectory/platform/member/query";
import {
  type QueryClient,
  queryOptions,
  useInfiniteQuery,
  useMutation,
  useMutationState,
  useQuery,
  useQueryClient,
} from "@tanstack/react-query";
import { useEffect, useRef } from "react";
import { forgetStale, type ReadyPhoto, uploadPhotos } from "./talk-photos";

/** 열어 둔 대화와 목록을 다시 묻는 간격. 가려진 창에서는 묻지 않아요. */
const TALK_MS = 5_000;
const TALKS_MS = 30_000;

export const TALKS_KEY = ["talks"] as const;
export const talkKey = (id: string) => ["talk", id] as const;
export const saidKey = (id: string) => ["talk", id, "said"] as const;
const sayKey = (id: string) => ["talk", id, "say"] as const;
const at = (conversation_id: string) => ({ path: { conversation_id } });

/** 나와 내 소속의 대화들, 마지막 글이 새것부터 한 쪽씩. */
export const useTalks = (enabled = true) =>
  useInfiniteQuery({
    queryKey: TALKS_KEY,
    queryFn: async ({ pageParam, signal }) =>
      (await myConversations({ signal, query: pageParam ? { page_token: pageParam } : {} })).data,
    initialPageParam: null as string | null,
    getNextPageParam: (page) => page.next_page_token,
    refetchInterval: TALKS_MS,
    refetchOnWindowFocus: true,
    enabled,
  });

/** 대화 하나. 내 것이 아니거나 없으면 null. */
export const talkQuery = (id: string) =>
  queryOptions({
    queryKey: talkKey(id),
    queryFn: async ({ signal }): Promise<Conversation | null> => {
      try {
        return (await myConversation({ ...at(id), signal })).data;
      } catch (error) {
        if (error instanceof PlatformError && error.status === 404) return null;
        throw error;
      }
    },
  });

/** 이 매물을 올린 쪽과 나누던 대화. 없으면 null. */
export const talkOfQuery = (listing_id: string) =>
  queryOptions({
    queryKey: ["talk-of", listing_id],
    queryFn: async ({ signal }): Promise<Conversation | null> => {
      const { data } = await myConversations({ signal, query: { listing_id } });
      return (
        data.items.find(({ other, for_a_buyer }) => other.kind !== "member" && !for_a_buyer) ?? null
      );
    },
    staleTime: 0,
  });

/** 순번마다 한 번씩, 앞의 것부터. */
const joined = (...pages: readonly (readonly ConversationMessage[])[]): ConversationMessage[] =>
  [...new Map(pages.flat().map((said) => [said.number, said])).values()].sort(
    (a, b) => a.number - b.number,
  );

const readSaid = async (
  id: string,
  query: { after?: number; before?: number },
  signal?: AbortSignal,
) => (await myConversationMessages({ ...at(id), query, ...(signal && { signal }) })).data;

/** 대화의 글들. 처음에는 마지막 쪽을 읽고, 다시 물을 때는 그 뒤에 온 것만 읽어 이어 붙여요. `more` 는 지난 글이 더 있는지예요. */
export const saidQuery = (id: string) =>
  queryOptions({
    queryKey: saidKey(id),
    queryFn: async ({ client, signal }): Promise<ConversationMessages> => {
      const had = client.getQueryData<ConversationMessages>(saidKey(id));
      if (!had) return readSaid(id, {}, signal);
      const fresh: ConversationMessage[] = [];
      let after = had.messages.at(-1)?.number ?? 0;
      let page: ConversationMessages;
      do {
        page = await readSaid(id, { after }, signal);
        fresh.push(...page.messages);
        after = page.messages.at(-1)?.number ?? after;
      } while (page.more && page.messages.length > 0);
      // 정해진 약속의 만날 곳은 대화의 답에 있어요.
      if (JSON.stringify(page.visits) !== JSON.stringify(had.visits)) {
        void client.invalidateQueries({ queryKey: talkKey(id), exact: true });
      }
      // 묻는 동안 지난 글이 위에 붙었을 수 있어요.
      const now = client.getQueryData<ConversationMessages>(saidKey(id)) ?? had;
      return withoutUnsent({ ...page, more: now.more, messages: joined(now.messages, fresh) });
    },
    refetchInterval: TALK_MS,
    refetchOnWindowFocus: true,
    staleTime: 0,
  });

async function readEarlier(client: QueryClient, id: string): Promise<void> {
  const first = client.getQueryData<ConversationMessages>(saidKey(id))?.messages[0]?.number;
  if (first === undefined) return;
  const page = await readSaid(id, { before: first });
  client.setQueryData<ConversationMessages>(
    saidKey(id),
    (now) => now && { ...now, more: page.more, messages: joined(page.messages, now.messages) },
  );
}

/** 보내려는 글. `key` 가 같으면 다시 보내도 글은 하나예요. */
type Saying = {
  readonly key: string;
  readonly text: string;
  readonly photos: readonly ReadyPhoto[];
};

/** 화면의 글 하나: 서버가 받은 것이거나, 아직 가지 않은 내 것. `photos` 는 이 창에서 붙인 사진이라, 보낸 뒤에도 다시 받지 않아요. */
export type Line = { readonly id: string; readonly photos?: readonly ReadyPhoto[] | undefined } & (
  | { readonly said: ConversationMessage; readonly error?: never; readonly text?: never }
  | { readonly said?: never; readonly text: string; readonly error: unknown }
);

/** 지운 글은 이미 받아 둔 것도 비워요. */
const withoutUnsent = (page: ConversationMessages): ConversationMessages => {
  const unsent = new Set(page.unsent);
  return {
    ...page,
    messages: page.messages.map((said) =>
      unsent.has(said.number) && !said.unsent
        ? { ...said, text: "", photos: [], unsent: true }
        : said,
    ),
  };
};

/** 대화의 글을 읽고, 쓰고, 읽은 것을 알려요. 못 보낸 글은 다른 화면에 다녀와도 남아 있어요. */
export function useSaid(id: string) {
  const client = useQueryClient();
  const read = useQuery(saidQuery(id));
  const earlier = useMutation({ mutationFn: () => readEarlier(client, id) });
  const say = useMutation({
    mutationKey: sayKey(id),
    // 적은 차례대로 하나씩 가요.
    scope: { id: `talk:${id}` },
    gcTime: Number.POSITIVE_INFINITY,
    mutationFn: async ({ key, text, photos }: Saying) => {
      const photo_ids = await uploadPhotos(id, photos);
      const headers = { "Idempotency-Key": key };
      const body = { text, ...(photo_ids.length > 0 && { photo_ids }) };
      return (await sendMessage({ ...at(id), body, headers })).data;
    },
    onError: (error, { photos }) => forgetStale(error, photos),
    onSettled: () => {
      void client.invalidateQueries({ queryKey: TALKS_KEY });
      void client.invalidateQueries({ queryKey: saidKey(id) });
    },
  });
  const tries = useMutationState({
    filters: { mutationKey: sayKey(id), exact: true },
    select: ({ state }) => ({
      ...(state.variables as Saying),
      data: state.data as ConversationMessage | undefined,
      error: state.error,
    }),
  });
  // 같은 글을 다시 보냈으면 마지막 것만.
  const mine = [...new Map(tries.map((each) => [each.key, each])).values()];
  const mineOf = new Map(mine.map((each) => [each.data?.number, each]));
  const messages = joined(
    mine.flatMap(({ data }) => data ?? []),
    read.data?.messages ?? [],
  );
  const lines: Line[] = [
    ...messages.map((said) => {
      const { key, photos } = mineOf.get(said.number) ?? {};
      return { id: key ?? String(said.number), said, photos };
    }),
    ...mine
      .filter(({ data }) => !data)
      .map(({ key, text, photos, error }) => ({ id: key, text, photos, error })),
  ];
  useRead(id, read.data?.messages.at(-1)?.number);
  return {
    read,
    lines,
    earlier: {
      failed: earlier.isError,
      load: () => earlier.isPending || earlier.mutate(),
    },
    say: (text: string, photos: readonly ReadyPhoto[]) =>
      say.mutate({ key: crypto.randomUUID(), text, photos }),
    again: (id: string) => {
      const had = mine.find(({ key }) => key === id);
      if (had) say.mutate({ key: id, text: had.text, photos: had.photos });
    },
  };
}

/** 마지막 글까지 읽었다고 알려요. 목록과 메뉴의 숫자가 줄어요. */
function useRead(id: string, last: number | undefined): void {
  const client = useQueryClient();
  const told = useRef(0);
  useEffect(() => {
    if (last === undefined || last <= told.current) return;
    told.current = last;
    readConversation({ ...at(id), body: { number: last } })
      .then(() => {
        void client.invalidateQueries({ queryKey: TALKS_KEY });
        void client.invalidateQueries({ queryKey: unreadNotificationsQueryKey() });
      })
      // 다음 글이 오면 다시 알려요.
      .catch(() => {
        told.current = 0;
      });
  }, [client, id, last]);
}

const TURNS = {
  close: closeConversation,
  reopen: reopenConversation,
  block: blockConversation,
  unblock: unblockConversation,
} as const;
export type Turn = keyof typeof TURNS;

/** 대화를 닫고, 다시 열고, 차단하고, 풀어요. */
export function useTurn(id: string) {
  const client = useQueryClient();
  return useMutation({
    mutationFn: async (turn: Turn) => {
      await TURNS[turn](at(id));
    },
    // 중개법인의 연락을 그만 받으면 그곳의 다른 대화도 함께 막혀요.
    onSettled: () =>
      Promise.all([TALKS_KEY, ["talk"]].map((queryKey) => client.invalidateQueries({ queryKey }))),
  });
}

/** 보낸 글을 지워요. 상대에게서도 사라져요. */
export function useUnsay(id: string) {
  const client = useQueryClient();
  return useMutation({
    mutationFn: async (number: number) => {
      await unsendMessage({ path: { conversation_id: id, number } });
    },
    onSuccess: (_, number) =>
      client.setQueryData<ConversationMessages>(
        saidKey(id),
        (now) => now && withoutUnsent({ ...now, unsent: [...now.unsent, number] }),
      ),
    onSettled: () =>
      Promise.all(
        [TALKS_KEY, saidKey(id)].map((queryKey) => client.invalidateQueries({ queryKey })),
      ),
  });
}

/** 받은 글을 신고해요. 상대에게는 알리지 않아요. */
export const useReport = (id: string) =>
  useMutation({
    mutationFn: async ({ number, ...body }: NewConversationReport & { number: number }) => {
      await reportMessage({ path: { conversation_id: id, number }, body });
    },
  });
