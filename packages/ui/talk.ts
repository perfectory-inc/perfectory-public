import {
  type QueryClient,
  type QueryKey,
  queryOptions,
  useMutation,
  useMutationState,
  useQuery,
  useQueryClient,
} from "@tanstack/react-query";
import { useEffect, useEffectEvent, useRef } from "react";
import limits from "./generated/talk-limits.json";
import { forgetUploads, type ReadyPhoto, uploadOnce } from "./photo";
import { useSend } from "./send";
import { type Typed, useSaysTyping, useTyping } from "./typing";

/** How often an open conversation is asked for what is new, and how often while its news is heard: a stream may be cut unseen. */
const ASK_MS = 5_000;
export const HEARD_MS = 60_000;

/** What the member service takes and keeps of a conversation: never written on a screen by hand. */
export const TALK_LIMITS = limits;

/** Whether who reads a message may take it back now. */
export const mayUnsend = ({ unsend_until }: { readonly unsend_until: string | null }): boolean =>
  unsend_until !== null && Date.now() < Date.parse(unsend_until);

/** What is looked at here of a message as the member service writes it. */
export interface Said {
  readonly number: number;
  readonly mine: boolean;
  readonly text: string;
  readonly photos: readonly unknown[];
  readonly listing: unknown;
  readonly visit: unknown;
  readonly reply_to: null | {
    readonly number: number;
    readonly text: string;
    readonly photos: number;
    readonly listing: boolean;
    readonly unsent: boolean;
  };
  readonly unsent: boolean;
  /** The key it was sent with, told only to who sent it. */
  readonly idempotency_key: string | null;
}

/** Messages of a conversation, the oldest first. `more`: there are others before them, or after them when those were asked. */
export interface SaidPage<Message extends Said> {
  readonly messages: Message[];
  readonly more: boolean;
  /** Which of the messages were taken back, since they may be here already. */
  readonly unsent: number[];
  readonly state: string;
  readonly visits: readonly unknown[];
}

/** A message on its way. Sent again with the same `key`, it is written once. `With` is what else goes along. */
export type Saying<With> = With & {
  readonly key: string;
  readonly text: string;
  readonly photos: readonly ReadyPhoto[];
};

/** How a web asks the member service, each in its own way: a member's by its generated client, the staff's by theirs. */
export interface TalkWays<Message extends Said, Page extends SaidPage<Message>, With> {
  read: (
    id: string,
    query: { after?: number; before?: number },
    signal?: AbortSignal,
  ) => Promise<Page>;
  send: (id: string, saying: Saying<With>, photos: string[]) => Promise<Message>;
  /** Uploads a photo and gives its number. */
  upload: (id: string, photo: Blob) => Promise<string>;
  /** Whether it was refused because the service threw the uploaded photos away meanwhile. */
  lostPhotos: (error: Error) => boolean;
  tellRead: (id: string, number: number) => Promise<unknown>;
  tellTyping: (id: string) => Promise<unknown>;
  /** What else shows the conversation, to read again after the act; `heard`: its news brings that change by itself. */
  shownIn: (act: "said" | "read" | "unsaid", heard: boolean) => readonly QueryKey[];
}

/** The conversation itself, and its messages. */
export const talkKey = (id: string) => ["talk", id] as const;
export const saidKey = (id: string) => ["talk", id, "said"] as const;
const sayKey = (id: string) => ["talk", id, "say"] as const;

/** Each number once, the last of its messages, in order. */
const joined = <Message extends Said>(...some: readonly (readonly Message[])[]): Message[] =>
  [...new Map(some.flat().map((said) => [said.number, said])).values()].sort(
    (a, b) => a.number - b.number,
  );

/** `page` without what the messages taken back said, in the answers to them too. */
function withoutUnsent<Message extends Said, Page extends SaidPage<Message>>(page: Page): Page {
  const unsent = new Set(page.unsent);
  const messages = page.messages.map((said) => {
    if (unsent.has(said.number) && !said.unsent) {
      const nothing = { text: "", photos: [], listing: null, visit: null, reply_to: null };
      return { ...said, ...nothing, unsent: true };
    }
    const { reply_to } = said;
    return reply_to && unsent.has(reply_to.number) && !reply_to.unsent
      ? { ...said, reply_to: { ...reply_to, text: "", photos: 0, listing: false, unsent: true } }
      : said;
  });
  return { ...page, messages };
}

/** `had` with the messages that came by themselves, or nothing when some between them are missing. */
export function withNew<Message extends Said, Page extends SaidPage<Message>>(
  had: Page,
  news: Page,
): Page | undefined {
  const last = had.messages.at(-1)?.number ?? 0;
  const first = news.messages[0]?.number ?? 0;
  if (news.more && first > last + 1) return;
  return withoutUnsent<Message, Page>({
    ...news,
    more: had.more,
    messages: joined(had.messages, news.messages),
  });
}

/** The messages of a conversation: the last page at first, and then only what came after it. `more`: there are earlier ones. */
const saidQuery = <Message extends Said, Page extends SaidPage<Message>, With>(
  ways: TalkWays<Message, Page, With>,
  id: string,
) =>
  queryOptions({
    queryKey: saidKey(id),
    queryFn: async ({ client, signal }): Promise<Page> => {
      const had = client.getQueryData<Page>(saidKey(id));
      if (!had) return ways.read(id, {}, signal);
      const fresh: Message[] = [];
      let after = had.messages.at(-1)?.number ?? 0;
      let page: Page;
      do {
        page = await ways.read(id, { after }, signal);
        fresh.push(...page.messages);
        after = page.messages.at(-1)?.number ?? after;
      } while (page.more && page.messages.length > 0);
      // Where an agreed visit is held is said by the conversation itself.
      if (JSON.stringify(page.visits) !== JSON.stringify(had.visits)) {
        void client.invalidateQueries({ queryKey: talkKey(id), exact: true });
      }
      // Earlier ones may have been put above meanwhile.
      const now = client.getQueryData<Page>(saidKey(id)) ?? had;
      return withoutUnsent<Message, Page>({
        ...page,
        more: now.more,
        messages: joined(now.messages, fresh),
      });
    },
    refetchOnWindowFocus: true,
    staleTime: 0,
  });

async function readEarlier<Message extends Said, Page extends SaidPage<Message>, With>(
  client: QueryClient,
  ways: TalkWays<Message, Page, With>,
  id: string,
): Promise<void> {
  const first = client.getQueryData<Page>(saidKey(id))?.messages[0]?.number;
  if (first === undefined) return;
  const page = await ways.read(id, { before: first });
  client.setQueryData<Page>(
    saidKey(id),
    (now) => now && { ...now, more: page.more, messages: joined(page.messages, now.messages) },
  );
}

/** Reads earlier ones until the one of `number` is here. */
async function readBackTo<Message extends Said, Page extends SaidPage<Message>, With>(
  client: QueryClient,
  ways: TalkWays<Message, Page, With>,
  id: string,
  number: number,
): Promise<void> {
  const now = () => client.getQueryData<Page>(saidKey(id));
  const firstOf = () => now()?.messages[0]?.number ?? 0;
  for (let first = firstOf(); now()?.more && first > number; first = firstOf()) {
    await readEarlier(client, ways, id);
    if (firstOf() === first) return;
  }
}

/**
 * One message on the screen: one the service has, or one of this window's that is not there yet. It keeps its `id` and the
 * `photos` picked here once it is sent, so that they are not fetched again.
 */
export type Line<Message extends Said, With> = {
  readonly id: string;
  readonly photos?: readonly ReadyPhoto[] | undefined;
} & (
  | ({ readonly said: Message } & { readonly [K in "error" | "text" | keyof With]?: never })
  | (With & { readonly said?: never; readonly text: string; readonly error: Error | null })
);

const again = (client: QueryClient, keys: readonly QueryKey[]) =>
  Promise.all(keys.map((queryKey) => client.invalidateQueries({ queryKey })));

/** One conversation as it goes on: reads it, writes in it and says what was read. What did not go is still here after a look at another screen. */
export function useTalk<Message extends Said, Page extends SaidPage<Message>, With>(
  ways: TalkWays<Message, Page, With>,
  id: string,
  {
    heard,
    typed,
    reads = true,
    gcTime,
  }: {
    /** Whether the news of conversations is heard now, and where the other side types. */
    heard: boolean;
    typed: Typed;
    /** Whether who looks is one it is written to: only then is it read. */
    reads?: boolean;
    /** How long what was read is kept once no screen shows it. */
    gcTime?: number;
  },
) {
  const client = useQueryClient();
  const read = useQuery({
    ...saidQuery(ways, id),
    refetchInterval: heard ? HEARD_MS : ASK_MS,
    ...(gcTime !== undefined && { gcTime }),
  });
  const earlier = useSend({ shows: "after", send: () => readEarlier(client, ways, id) });
  const reach = useSend({
    shows: "after",
    send: (number: number) => readBackTo(client, ways, id, number),
  });
  // Not `useSend`: what was written outlives the screen, several at a time, each with the key it was written with.
  const say = useMutation({
    mutationKey: sayKey(id),
    // One after another, as they were written.
    scope: { id: `talk:${id}` },
    gcTime: Number.POSITIVE_INFINITY,
    mutationFn: async (saying: Saying<With>) =>
      ways.send(id, saying, await uploadOnce(saying.photos, (photo) => ways.upload(id, photo))),
    onError: (error, { photos }) => {
      // The next try uploads them again.
      if (ways.lostPhotos(error)) forgetUploads(photos);
    },
    onSettled: (sent) => {
      const comes = heard && sent !== undefined;
      void again(client, [...ways.shownIn("said", comes), ...(comes ? [] : [saidKey(id)])]);
    },
  });
  const tries = useMutationState({
    filters: { mutationKey: sayKey(id), exact: true },
    select: ({ state }) => ({
      saying: state.variables as Saying<With>,
      sent: state.data as Message | undefined,
      error: state.error,
    }),
  });
  // The last try of each.
  const mine = [...new Map(tries.map((one) => [one.saying.key, one])).values()];
  const held = read.data?.messages ?? [];
  const first = held[0]?.number ?? 0;
  const messages = joined(
    // One before the first that is here would hide that others between them are not.
    mine.flatMap(({ sent }) => (sent && !(read.data?.more && sent.number < first) ? sent : [])),
    held,
  );
  const ownOf = ({ number, idempotency_key }: Message) =>
    mine.find(({ saying, sent }) => saying.key === idempotency_key || sent?.number === number);
  const lines: Line<Message, With>[] = [
    ...messages.map((said) => {
      const { key, photos } = ownOf(said)?.saying ?? {};
      return { id: key ?? String(said.number), said, photos } as Line<Message, With>;
    }),
    // Its news may come before its answer: then it is above already.
    ...mine
      .filter(
        ({ sent, saying }) =>
          !sent && !messages.some(({ idempotency_key }) => idempotency_key === saying.key),
      )
      .map(({ saying: { key, ...saying }, error }) => ({ id: key, ...saying, error })),
  ] as Line<Message, With>[];
  const theirs = held.findLast((said) => !said.mine)?.number;
  useTellsRead(ways, id, reads ? (theirs ?? held.at(-1)?.number) : undefined, heard);
  const typing = useTyping(typed.get(id), theirs);
  return {
    read,
    lines,
    /** The other side types, which nobody does in one that is shut. */
    typing: typing && read.data?.state === "open",
    onTyping: useSaysTyping(() => ways.tellTyping(id)),
    earlier: {
      failed: earlier.error !== null,
      load: () => earlier.send(),
    },
    reach,
    say: (text: string, photos: readonly ReadyPhoto[] = [], also?: With) =>
      say.mutate({ ...also, key: crypto.randomUUID(), text, photos } as Saying<With>),
    again: (id: string) => {
      const had = mine.find(({ saying }) => saying.key === id);
      if (had) say.mutate(had.saying);
    },
  };
}

/** Says that all up to `last` was read. */
function useTellsRead<Message extends Said, Page extends SaidPage<Message>, With>(
  ways: TalkWays<Message, Page, With>,
  id: string,
  last: number | undefined,
  heard: boolean,
): void {
  const client = useQueryClient();
  const told = useRef({ id, number: 0 });
  const tell = useEffectEvent((number: number) => {
    if (told.current.id === id && number <= told.current.number) return;
    told.current = { id, number };
    // Reading one that had unread messages changes it, and its news says so.
    const comes =
      heard && Boolean(client.getQueryData<{ unread: number } | null>(talkKey(id))?.unread);
    ways.tellRead(id, number).then(
      () => again(client, ways.shownIn("read", comes)),
      // Said again when the next message comes.
      () => {
        told.current = { id, number: 0 };
      },
    );
  });
  // biome-ignore lint/correctness/useExhaustiveDependencies: another conversation may end with the same number.
  useEffect(() => {
    if (last !== undefined) tell(last);
  }, [id, last]);
}

/** What follows once a message of one's own is taken back, from the other side too: `done` shows it gone by its number. */
export function useTookBack<Message extends Said, Page extends SaidPage<Message>, With>(
  ways: TalkWays<Message, Page, With>,
  id: string,
) {
  const client = useQueryClient();
  return {
    done: (number: number) => {
      client.setQueryData<Page>(
        saidKey(id),
        (now) => now && withoutUnsent<Message, Page>({ ...now, unsent: [...now.unsent, number] }),
      );
    },
    reread: () => again(client, [...ways.shownIn("unsaid", false), saidKey(id)]),
  };
}
