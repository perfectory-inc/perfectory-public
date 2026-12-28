"use client";

import { PlatformError } from "@perfectory/platform";
import {
  blockConversation,
  type Conversation,
  type ConversationListing,
  type ConversationMessage,
  type ConversationMessages,
  type ConversationNow,
  closeConversation,
  giveStreamPass,
  myConversation,
  myConversationMessages,
  myConversations,
  type NewConversationReport,
  type RepliedMessage,
  readConversation,
  reopenConversation,
  reportMessage,
  sayTyping,
  searchMyConversation,
  sendMessage,
  unblockConversation,
  unsendMessage,
} from "@perfectory/platform/member";
import { unreadNotificationsQueryKey } from "@perfectory/platform/member/query";
import { useConversationNews } from "@perfectory/ui/news";
import type { ReadyPhoto } from "@perfectory/ui/photo";
import { type Typed, useSaysTyping, useTyped, useTyping } from "@perfectory/ui/typing";
import {
  type InfiniteData,
  keepPreviousData,
  type QueryClient,
  queryOptions,
  useInfiniteQuery,
  useMutation,
  useMutationState,
  useQuery,
  useQueryClient,
} from "@tanstack/react-query";
import { createContext, useContext, useEffect, useRef } from "react";
import { whenLoggedOut } from "@/lib/auth/log-out";
import { env } from "@/lib/public-env";
import { forgetStale, uploadPhotos } from "./talk-photos";

/** 열어 둔 대화와 목록을 다시 묻는 간격. 가려진 창에서는 묻지 않아요. */
const TALK_MS = 5_000;
const TALKS_MS = 30_000;
/** 신호를 듣는 동안의 간격. 끊긴 줄 모르는 연결이 있어서 아주 안 묻지는 않아요. */
const HEARD_MS = 60_000;

type Heard = {
  /** 대화가 바뀌었다는 신호를 지금 듣고 있는지. */
  readonly heard: boolean;
  /** 상대가 글을 치고 있는 대화들. */
  readonly typed: Typed;
};
export const TalksHeard = createContext<Heard>({ heard: false, typed: new Map() });

export const TALKS_KEY = ["talks"] as const;
export const talkKey = (id: string) => ["talk", id] as const;
export const saidKey = (id: string) => ["talk", id, "said"] as const;
const sayKey = (id: string) => ["talk", id, "say"] as const;
const at = (conversation_id: string) => ({ path: { conversation_id } });

type Talks = InfiniteData<{
  readonly items: Conversation[];
  readonly next_page_token: string | null;
}>;
const wroteAt = (talk: Conversation | undefined) =>
  Date.parse(talk?.last_message?.sent_at ?? "") || 0;

/** 목록의 그 줄을 `talk` 로 고쳐요. 가장 새 글이면 맨 위로 올려요. 찾은 목록에는 새 줄을 끼우지 않아요. */
function inTalks(had: Talks, talk: Conversation, found: boolean): Talks {
  const id = talk.conversation_id;
  const rises = !found && wroteAt(talk) > wroteAt(had.pages[0]?.items[0]);
  return {
    ...had,
    pages: had.pages.map((page, nth) => {
      const items = rises
        ? page.items.filter((each) => each.conversation_id !== id)
        : page.items.map((each) => (each.conversation_id === id ? talk : each));
      return { ...page, items: rises && nth === 0 ? [talk, ...items] : items };
    }),
  };
}

/** 실려 온 새 글을 가진 글에 이어요. 그 사이의 순번이 비면 잇지 않아요. */
function withNew(had: ConversationMessages, news: ConversationMessages) {
  const last = had.messages.at(-1)?.number ?? 0;
  const first = news.messages[0]?.number ?? 0;
  if (news.more && first > last + 1) return;
  return withoutUnsent({ ...news, more: had.more, messages: joined(had.messages, news.messages) });
}

/** 신호에 실려 온 지금의 대화로 가진 값을 고쳐요. 아직 읽지 않았거나, 읽는 중이거나, 이을 수 없는 것만 다시 읽어요. */
function take(
  client: QueryClient,
  id: string,
  { conversation, messages, unread }: ConversationNow,
) {
  function change<Had>(queryKey: readonly unknown[], to: (had: Had) => Had | undefined) {
    const had = client.getQueryData<Had>(queryKey);
    const now = had && !client.isFetching({ queryKey, exact: true }) ? to(had) : undefined;
    if (now) client.setQueryData(queryKey, now);
    else void client.invalidateQueries({ queryKey, exact: true });
  }
  for (const { queryKey } of client.getQueryCache().findAll({ queryKey: TALKS_KEY })) {
    change<Talks>(queryKey, (had) => inTalks(had, conversation, Boolean(queryKey[1])));
  }
  change(talkKey(id), () => conversation);
  change<ConversationMessages>(saidKey(id), (had) => withNew(had, messages));
  if (unread) change(unreadNotificationsQueryKey(), () => unread);
}

/**
 * 신호를 회원 서비스에서 바로 열어요. 우리 웹을 거치면 열어 둔 화면마다 웹의 메모리를 써요. 로그인은 웹만 알아서, 한 번 쓰는
 * 입장표를 웹에서 받아 가요. 로그아웃하면 바로 닫아요.
 */
async function openNews(since: string, signal: AbortSignal): Promise<Response> {
  const closed = new AbortController();
  const close = () => closed.abort();
  signal.addEventListener("abort", close);
  whenLoggedOut(close, signal);
  const { pass } = (await giveStreamPass({ signal: closed.signal })).data;
  return fetch(`${env.NEXT_PUBLIC_PLATFORM_API_BASE_URL}/v1/stream${since}`, {
    headers: { authorization: `Bearer ${pass}` },
    signal: closed.signal,
  });
}

/** 대화가 바뀌었다는 신호를 듣고 바로 고쳐요. */
export function useTalkNews(): Heard {
  const client = useQueryClient();
  const [typed, hearTyping] = useTyped();
  const onNews = (id?: string, now?: ConversationNow) => {
    if (id && now) return take(client, id, now);
    for (const queryKey of [TALKS_KEY, id ? saidKey(id) : ["talk"], unreadNotificationsQueryKey()])
      void client.invalidateQueries({ queryKey });
  };
  return { heard: useConversationNews(openNews, onNews, hearTyping), typed };
}

/** 나와 내 소속의 대화들, 마지막 글이 새것부터 한 쪽씩. `q` 를 주면 상대 이름, 매물 주소, 의뢰 번호로 찾아요. */
export const useTalks = (enabled = true, q = "") =>
  useInfiniteQuery({
    queryKey: [...TALKS_KEY, q],
    queryFn: async ({ pageParam, signal }) => {
      const query = { ...(q && { q }), ...(pageParam && { page_token: pageParam }) };
      return (await myConversations({ signal, query })).data;
    },
    // 찾는 동안에도 찾는 칸은 제자리에 있어요.
    placeholderData: keepPreviousData,
    initialPageParam: null as string | null,
    getNextPageParam: (page) => page.next_page_token,
    refetchInterval: useContext(TalksHeard).heard ? HEARD_MS : TALKS_MS,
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

/** `number` 의 글이 있는 데까지 지난 글을 읽어요. */
async function readBackTo(client: QueryClient, id: string, number: number): Promise<void> {
  const now = () => client.getQueryData<ConversationMessages>(saidKey(id));
  const firstOf = () => now()?.messages[0]?.number ?? 0;
  for (let first = firstOf(); now()?.more && first > number; first = firstOf()) {
    await readEarlier(client, id);
    if (firstOf() === first) return;
  }
}

/** 이 대화의 글 가운데 `q` 가 든 것, 새것부터. `more` 는 더 있는지예요. */
export const foundQuery = (id: string, q: string) =>
  queryOptions({
    queryKey: ["talk", id, "found", q],
    queryFn: async ({ signal }) =>
      (await searchMyConversation({ ...at(id), query: { q }, signal })).data,
    staleTime: 0,
  });

/** 글에 함께 싣는 것: 우리 매물 하나, 답하는 글. */
type With = {
  readonly listing?: ConversationListing | undefined;
  readonly reply?: RepliedMessage | undefined;
};

/** 보내려는 글. `key` 가 같으면 다시 보내도 글은 하나예요. */
type Saying = With & {
  readonly key: string;
  readonly text: string;
  readonly photos: readonly ReadyPhoto[];
};

/** 화면의 글 하나: 서버가 받은 것이거나, 아직 가지 않은 내 것. `photos` 는 이 창에서 붙인 사진이라, 보낸 뒤에도 다시 받지 않아요. */
export type Line = { readonly id: string; readonly photos?: readonly ReadyPhoto[] | undefined } & (
  | ({ readonly said: ConversationMessage } & {
      readonly [K in "error" | "text" | keyof With]?: never;
    })
  | (With & { readonly said?: never; readonly text: string; readonly error: unknown })
);

/** 지운 글은 이미 받아 둔 것도 비워요. */
const withoutUnsent = (page: ConversationMessages): ConversationMessages => {
  const unsent = new Set(page.unsent);
  return {
    ...page,
    messages: page.messages.map((said) => {
      if (unsent.has(said.number) && !said.unsent) {
        return { ...said, text: "", photos: [], listing: null, reply_to: null, unsent: true };
      }
      const reply_to = said.reply_to;
      return reply_to && unsent.has(reply_to.number) && !reply_to.unsent
        ? { ...said, reply_to: { ...reply_to, text: "", unsent: true } }
        : said;
    }),
  };
};

/** 대화의 글을 읽고, 쓰고, 읽은 것을 알려요. 못 보낸 글은 다른 화면에 다녀와도 남아 있어요. */
export function useSaid(id: string) {
  const client = useQueryClient();
  const { heard, typed } = useContext(TalksHeard);
  const refetchInterval = heard ? HEARD_MS : TALK_MS;
  const read = useQuery({ ...saidQuery(id), refetchInterval });
  const earlier = useMutation({ mutationFn: () => readEarlier(client, id) });
  const reach = useMutation({ mutationFn: (number: number) => readBackTo(client, id, number) });
  const say = useMutation({
    mutationKey: sayKey(id),
    // 적은 차례대로 하나씩 가요.
    scope: { id: `talk:${id}` },
    gcTime: Number.POSITIVE_INFINITY,
    mutationFn: async ({ key, text, photos, listing, reply }: Saying) => {
      const photo_ids = await uploadPhotos(id, photos);
      const headers = { "Idempotency-Key": key };
      const body = {
        text,
        ...(photo_ids.length > 0 && { photo_ids }),
        ...(listing && { listing_id: listing.listing_id }),
        ...(reply && { reply_to: reply.number }),
      };
      return (await sendMessage({ ...at(id), body, headers })).data;
    },
    onError: (error, { photos }) => forgetStale(error, photos),
    onSettled: (sent) => {
      // 듣는 동안에는 이 글도 신호에 실려 와요.
      if (heard && sent) return;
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
  const mineOf = new Map<string | null, (typeof mine)[number]>(
    mine.map((each) => [each.key, each]),
  );
  const messages = joined(
    mine.flatMap(({ data }) => data ?? []),
    read.data?.messages ?? [],
  );
  const lines: Line[] = [
    ...messages.map((said) => {
      const { key, photos } = mineOf.get(said.idempotency_key) ?? {};
      return { id: key ?? String(said.number), said, photos };
    }),
    // 신호가 답보다 먼저 오면 이미 위에 있어요.
    ...mine
      .filter(({ data, key }) => !data && !messages.some((said) => said.idempotency_key === key))
      .map(({ key, data: _, ...saying }) => ({ id: key, ...saying })),
  ];
  const held = read.data?.messages ?? [];
  const theirs = held.findLast(({ mine }) => !mine)?.number;
  useRead(id, theirs ?? held.at(-1)?.number, heard);
  const typing = useTyping(typed.get(id), theirs);
  return {
    read,
    lines,
    /** 상대가 글을 치고 있어요. 닫힌 대화에서는 아니에요. */
    typing: typing && read.data?.state === "open",
    onTyping: useSaysTyping(() => sayTyping(at(id))),
    earlier: {
      failed: earlier.isError,
      load: () => earlier.isPending || earlier.mutate(),
    },
    reach,
    say: (text: string, photos: readonly ReadyPhoto[] = [], also: With = {}) =>
      say.mutate({ key: crypto.randomUUID(), text, photos, ...also }),
    again: (id: string) => {
      const had = mine.find(({ key }) => key === id);
      if (!had) return;
      const { data: _, error: __, ...saying } = had;
      say.mutate(saying);
    },
  };
}

/** 상대의 마지막 글까지 읽었다고 알려요. 목록과 메뉴의 숫자가 줄어요. */
function useRead(id: string, last: number | undefined, heard: boolean): void {
  const client = useQueryClient();
  const told = useRef(0);
  useEffect(() => {
    if (last === undefined || last <= told.current) return;
    told.current = last;
    // 안 읽은 글이 있던 대화는 읽으면 바뀌고, 듣는 동안에는 그 신호가 와요.
    const comes = heard && Boolean(client.getQueryData<Conversation>(talkKey(id))?.unread);
    readConversation({ ...at(id), body: { number: last } })
      .then(() => {
        if (comes) return;
        void client.invalidateQueries({ queryKey: TALKS_KEY });
        void client.invalidateQueries({ queryKey: unreadNotificationsQueryKey() });
      })
      // 다음 글이 오면 다시 알려요.
      .catch(() => {
        told.current = 0;
      });
  }, [client, heard, id, last]);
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
