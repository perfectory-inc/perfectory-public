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
import { readOf } from "@perfectory/ui/read";
import {
  HEARD_MS,
  saidKey,
  type Line as TalkLine,
  type TalkWays,
  talkKey,
  useTalk,
  useTookBack,
  withNew,
} from "@perfectory/ui/talk";
import { type Typed, useTyped } from "@perfectory/ui/typing";
import {
  type InfiniteData,
  infiniteQueryOptions,
  keepPreviousData,
  type QueryClient,
  queryOptions,
  useQueryClient,
} from "@tanstack/react-query";
import { createContext, useContext } from "react";
import { refusalOf } from "@/lib/api/refusal";
import { whenLoggedOut } from "@/lib/auth/log-out";
import { env } from "@/lib/public-env";
import { KEPT_MS } from "@/lib/query";
import { type Telling, useSend } from "@/lib/send";
import { uploadPhoto } from "./talk-photos";
import { TALKS_KEY } from "./talks-key";

/** 목록을 다시 묻는 간격. 가려진 창에서는 묻지 않아요. */
const TALKS_MS = 30_000;

type Heard = {
  /** 대화가 바뀌었다는 신호를 지금 듣고 있는지. */
  readonly heard: boolean;
  /** 상대가 글을 치고 있는 대화들. */
  readonly typed: Typed;
};
export const TalksHeard = createContext<Heard>({ heard: false, typed: new Map() });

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
  return { heard: useConversationNews(openNews, onNews, hearTyping, KEPT_MS), typed };
}

/** 나와 내 소속의 대화들, 마지막 글이 새것부터 한 쪽씩. `q` 를 주면 상대 이름, 매물 주소, 의뢰 번호로 찾아요. 신호를 듣는 동안(`heard`)에는 드물게 물어요. */
export const talksQuery = (heard: boolean, q: string) =>
  infiniteQueryOptions({
    queryKey: [...TALKS_KEY, q],
    queryFn: async ({ pageParam, signal }) => {
      const query = { ...(q && { q }), ...(pageParam && { page_token: pageParam }) };
      return (await myConversations({ signal, query })).data;
    },
    // 찾는 동안에도 찾는 칸은 제자리에 있어요.
    placeholderData: keepPreviousData,
    initialPageParam: null as string | null,
    getNextPageParam: (page) => page.next_page_token,
    refetchInterval: heard ? HEARD_MS : TALKS_MS,
    refetchOnWindowFocus: true,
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
export type Line = TalkLine<ConversationMessage, With>;

const WAYS: TalkWays<ConversationMessage, ConversationMessages, With> = {
  read: async (id, query, signal) =>
    (await myConversationMessages({ ...at(id), query, ...(signal && { signal }) })).data,
  send: async (id, { key, text, listing, reply }, photo_ids) => {
    const headers = { "Idempotency-Key": key };
    const body = {
      text,
      ...(photo_ids.length > 0 && { photo_ids }),
      ...(listing && { listing_id: listing.listing_id }),
      ...(reply && { reply_to: reply.number }),
    };
    return (await sendMessage({ ...at(id), body, headers })).data;
  },
  upload: uploadPhoto,
  lostPhotos: (error) => refusalOf(error).code === "photo_not_ready",
  tellRead: (id, number) => readConversation({ ...at(id), body: { number } }),
  tellTyping: (id) => sayTyping(at(id)),
  // 듣는 동안에는 목록과 메뉴의 숫자도 신호에 실려 와요.
  shownIn: (act, comes) => {
    if (comes) return [];
    return act === "read" ? [TALKS_KEY, unreadNotificationsQueryKey()] : [TALKS_KEY];
  },
};

/** 대화의 글을 읽고, 쓰고, 읽은 것을 알려요. 못 보낸 글은 다른 화면에 다녀와도 남아 있어요. */
export function useSaid(id: string) {
  const { read, ...said } = useTalk(WAYS, id, useContext(TalksHeard));
  return { ...said, read: readOf(read) };
}

/** 보낸 글을 지워요. 상대에게서도 사라져요. */
export function useUnsay(id: string, telling: Telling) {
  const { done, reread } = useTookBack(WAYS, id);
  return useSend({
    send: (number: number) => unsendMessage({ path: { conversation_id: id, number } }),
    shows: "after",
    done: (_, number) => done(number),
    reread,
    ...telling,
  });
}

const TURNS = {
  close: closeConversation,
  reopen: reopenConversation,
  block: blockConversation,
  unblock: unblockConversation,
} as const;
export type Turn = keyof typeof TURNS;

/** 대화를 닫고, 다시 열고, 차단하고, 풀어요. */
export function useTurn(id: string, telling: Telling) {
  const client = useQueryClient();
  return useSend({
    send: async (turn: Turn, headers) => {
      await TURNS[turn]({ ...at(id), headers });
    },
    shows: "after",
    // 중개법인의 연락을 그만 받으면 그곳의 다른 대화도 함께 막혀요.
    reread: () =>
      Promise.all([TALKS_KEY, ["talk"]].map((queryKey) => client.invalidateQueries({ queryKey }))),
    ...telling,
  });
}

/** 받은 글을 신고해요. 상대에게는 알리지 않아요. */
export const useReport = (id: string, telling: Telling) =>
  useSend({
    send: async ({ number, ...body }: NewConversationReport & { number: number }, headers) => {
      await reportMessage({ path: { conversation_id: id, number }, body, headers });
    },
    shows: "after",
    ...telling,
  });
