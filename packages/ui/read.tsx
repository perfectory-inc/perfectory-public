"use client";

import {
  type DehydratedState,
  HydrationBoundary,
  hashKey,
  type InfiniteData,
  type QueryKey,
  skipToken,
  type UseInfiniteQueryOptions,
  type UseInfiniteQueryResult,
  type UseQueryOptions,
  type UseQueryResult,
  useInfiniteQuery,
  useQueries,
  useQuery,
} from "@tanstack/react-query";
import {
  createContext,
  type ReactNode,
  useContext,
  useEffect,
  useMemo,
  useSyncExternalStore,
} from "react";
import { type Lost, useTellLost } from "./parts/lost";

export { type Lost, LostReads } from "./parts/lost";

type Now<T> =
  | { readonly is: "waiting" }
  | { readonly is: "lost"; readonly lost: Lost }
  | { readonly is: "read"; readonly value: T };

type ValuesOf<Of> = {
  -readonly [Name in keyof Of]: Of[Name] extends Read<infer T> ? T : never;
};

/** 읽는 것 하나. 값은 세 경우를 다 말해야 나온다: 못 읽은 것을 말없이 비워 두면 없는 것으로 읽힌다. */
export class Read<out T> {
  readonly #now: Now<T>;

  constructor(now: Now<T>) {
    this.#now = now;
  }

  match<To>(to: { waiting: () => To; lost: (lost: Lost) => To; read: (value: T) => To }): To {
    const now = this.#now;
    if (now.is === "waiting") return to.waiting();
    return now.is === "lost" ? to.lost(now.lost) : to.read(now.value);
  }

  map<To>(to: (value: T) => To): Read<To> {
    return this.flatMap((value) => Read.of(to(value)));
  }

  /** 앞의 것을 읽은 다음의 것. */
  flatMap<To>(to: (value: T) => Read<To>): Read<To> {
    const now = this.#now;
    return now.is === "read" ? to(now.value) : new Read<To>(now);
  }

  /** 아직 읽는 중인 것. */
  static readonly waiting: Read<never> = new Read<never>({ is: "waiting" });

  static of<T>(value: T): Read<T> {
    return new Read({ is: "read", value });
  }

  /** 모두 읽어야 읽은 것이다. 하나라도 못 읽었으면 못 읽은 것이고, 다시 읽기는 못 읽은 것만 다시 읽는다. */
  static all<const Of extends readonly Read<unknown>[] | Readonly<Record<string, Read<unknown>>>>(
    of: Of,
  ): Read<ValuesOf<Of>> {
    const each = Object.entries<Read<unknown>>(of).map(([name, read]) => ({
      name,
      now: read.#now,
    }));
    const [first, ...others] = each.flatMap(({ now }) => (now.is === "lost" ? now.lost : []));
    if (first) {
      const again = () => {
        for (const one of [first, ...others]) one.again();
      };
      return new Read({ is: "lost", lost: { error: first.error, again } });
    }
    const read = each.flatMap(({ name, now }) =>
      now.is === "read" ? [[name, now.value] as const] : [],
    );
    if (read.length < each.length) return Read.waiting;
    const values = Array.isArray(of) ? read.map(([, value]) => value) : Object.fromEntries(read);
    return Read.of(values as ValuesOf<Of>);
  }
}

const NOTHING: ReadonlySet<string> = new Set();
const Given = createContext(NOTHING);

/** 서버가 읽어 보낸 것을 그 안에서 읽은 것으로 둔다. */
export function GivenReads({
  state,
  children,
}: {
  state: DehydratedState | null | undefined;
  children: ReactNode;
}) {
  const had = useContext(Given);
  const given = useMemo(
    () => new Set([...had, ...(state?.queries.map(({ queryHash }) => queryHash) ?? [])]),
    [had, state],
  );
  return (
    <Given value={given}>
      <HydrationBoundary state={state}>{children}</HydrationBoundary>
    </Given>
  );
}

const never = () => () => {};
const yes = () => true;
const no = () => false;
export const isWaiting = (read: Read<unknown>): boolean =>
  read.match({ waiting: yes, lost: no, read: no });
const isLost = (read: Read<unknown>) => read.match({ waiting: no, lost: yes, read: no });

/**
 * 서버가 그린 것을 이어받는 동안에는 서버가 준 것만 읽은 것이다. 그동안 브라우저의 다른 부품이 먼저 읽어 둔 것을 보이면
 * 서버가 그린 것과 달라서, React 가 그 판을 버리고 처음부터 다시 그린다.
 */
function useGiven<T>(keys: readonly QueryKey[], reads: readonly Read<T>[]): readonly Read<T>[] {
  const given = useContext(Given);
  const isEarly = (read: Read<T>, at: number) =>
    !isWaiting(read) && !given.has(hashKey(keys[at] ?? []));
  const takingOver = useSyncExternalStore(
    never,
    () => false,
    () => reads.some(isEarly),
  );
  if (!takingOver) return reads;
  return reads.map((read, at) => (isEarly(read, at) ? Read.waiting : read));
}

/** 이미 물은 것 하나. 여기서는 `useRead` 로 묻고, 이것은 물음까지 가진 부품(`useTalk`)의 답에만 쓴다. */
export function readOf<T>(query: UseQueryResult<T, unknown>): Read<T> {
  if (query.isPending) return Read.waiting;
  if (query.isLoadingError) {
    return new Read({
      is: "lost",
      lost: { error: query.error, again: () => void query.refetch() },
    });
  }
  return Read.of(query.data as T);
}

const NOT_ASKED = { queryKey: ["not-asked"], queryFn: skipToken };

/**
 * 읽는다. 못 읽었다가 다시 읽는 동안은 기다리는 것이고, 한 번 읽은 것은 다시 읽지 못해도 읽은 것이다. 묻지 않을 때는
 * `enabled` 대신 `null` 을 준다: `enabled` 로 막으면 끝없이 기다리는 것과 가를 수 없다.
 */
export function useRead<Raw = unknown, E = Error, T = Raw, Key extends QueryKey = QueryKey>(
  query: UseQueryOptions<Raw, E, T, Key>,
): Read<T>;
/** 물음이 없으면 읽을 것이 없는 것이다(`undefined`). */
export function useRead<Raw = unknown, E = Error, T = Raw, Key extends QueryKey = QueryKey>(
  query: UseQueryOptions<Raw, E, T, Key> | null,
): Read<T | undefined>;
export function useRead<Raw = unknown, E = Error, T = Raw, Key extends QueryKey = QueryKey>(
  query: UseQueryOptions<Raw, E, T, Key> | null,
): Read<T | undefined> {
  const read = readOf(useQuery((query ?? NOT_ASKED) as UseQueryOptions<Raw, E, T, Key>));
  const [given = read] = useGiven([query?.queryKey ?? []], [read]);
  return query ? given : Read.of(undefined);
}

const readsOf = (queries: readonly UseQueryResult<unknown, unknown>[]) => queries.map(readOf);

/** 여럿을 읽는다. 답이 그대로면 같은 배열이라, 받은 쪽이 다시 셈하지 않는다. */
export function useReads<Raw = unknown, E = Error, T = Raw, Key extends QueryKey = QueryKey>(
  queries: readonly UseQueryOptions<Raw, E, T, Key>[],
): readonly Read<T>[] {
  const reads = useQueries({ queries, combine: readsOf }) as readonly Read<T>[];
  return useGiven(
    queries.map(({ queryKey }) => queryKey),
    reads,
  );
}

type Next =
  | { readonly is: "whole" }
  | { readonly is: "more"; readonly next: () => void; readonly busy: boolean }
  | { readonly is: "lost"; readonly again: () => void };

/** 한 쪽씩 읽는 목록. 읽은 쪽은 세 경우를 다 말해야 나온다: 못 읽은 다음 쪽을 말없이 두면 거기서 끝난 것으로 읽힌다. */
export class Pages<out Page> {
  readonly #pages: readonly Page[];
  readonly #next: Next;

  constructor(pages: readonly Page[], next: Next) {
    this.#pages = pages;
    this.#next = next;
  }

  match<To>(to: {
    /** 끝까지 읽었다. */
    whole: (pages: readonly Page[]) => To;
    more: (pages: readonly Page[], next: () => void, busy: boolean) => To;
    /** 다음 쪽을 못 읽었다. 앞의 것은 그대로다. */
    lost: (pages: readonly Page[], again: () => void) => To;
  }): To {
    const now = this.#next;
    if (now.is === "whole") return to.whole(this.#pages);
    if (now.is === "lost") return to.lost(this.#pages, now.again);
    return to.more(this.#pages, now.next, now.busy);
  }
}

type AskPages<Page, E, Key extends QueryKey, At> = UseInfiniteQueryOptions<
  Page,
  E,
  InfiniteData<Page, At>,
  Key,
  At
>;

const NO_PAGES = { ...NOT_ASKED, initialPageParam: undefined, getNextPageParam: () => undefined };

function usePaged<Page, E = Error, Key extends QueryKey = QueryKey, At = unknown>(
  query: AskPages<Page, E, Key, At> | null,
) {
  const read = useInfiniteQuery((query ?? NO_PAGES) as AskPages<Page, E, Key, At>);
  const all = readOf(read);
  const [given = all] = useGiven([query?.queryKey ?? []], [all]);
  return { read, now: given.map(({ pages }) => pages) };
}

/** 한 쪽씩 이어 읽는다. */
export function usePages<Page, E = Error, Key extends QueryKey = QueryKey, At = unknown>(
  query: AskPages<Page, E, Key, At>,
): Read<Pages<Page>>;
export function usePages<Page, E = Error, Key extends QueryKey = QueryKey, At = unknown>(
  query: AskPages<Page, E, Key, At> | null,
): Read<Pages<Page> | undefined>;
export function usePages<Page, E = Error, Key extends QueryKey = QueryKey, At = unknown>(
  query: AskPages<Page, E, Key, At> | null,
): Read<Pages<Page> | undefined> {
  const { read, now } = usePaged(query);
  if (!query) return Read.of(undefined);
  return now.map((pages) => new Pages(pages, nextOf(read)));
}

function nextOf(read: UseInfiniteQueryResult<unknown, unknown>): Next {
  const { hasNextPage, isFetchingNextPage: busy, isFetchNextPageError } = read;
  if (!hasNextPage) return { is: "whole" };
  // 읽는 중에 또 부르면 하던 것을 끊고 처음부터 다시 묻는다.
  const next = () => void (busy || read.fetchNextPage());
  // 다시 읽는 동안은 기다리는 것이다.
  return isFetchNextPageError && !busy ? { is: "lost", again: next } : { is: "more", next, busy };
}

/** 끝까지 읽는다. `enough` 면 거기서 그만 읽는다. */
export function useWhole<Page, E = Error, Key extends QueryKey = QueryKey, At = unknown>(
  query: AskPages<Page, E, Key, At>,
  enough?: (pages: readonly Page[]) => boolean,
): Read<readonly Page[]>;
export function useWhole<Page, E = Error, Key extends QueryKey = QueryKey, At = unknown>(
  query: AskPages<Page, E, Key, At> | null,
  enough?: (pages: readonly Page[]) => boolean,
): Read<readonly Page[] | undefined>;
export function useWhole<Page, E = Error, Key extends QueryKey = QueryKey, At = unknown>(
  query: AskPages<Page, E, Key, At> | null,
  enough: (pages: readonly Page[]) => boolean = () => false,
): Read<readonly Page[] | undefined> {
  const { read, now } = usePaged(query);
  const { hasNextPage, isFetching, isFetchNextPageError: lost, error, fetchNextPage } = read;
  const left = now.match({ waiting: no, lost: no, read: (pages) => hasNextPage && !enough(pages) });
  const next = left && !isFetching && !lost;
  const had = read.data?.pages.length;
  // biome-ignore lint/correctness/useExhaustiveDependencies: 한 쪽이 그리기 전에 와 버리면 `next` 는 그대로다. 쪽 수가 다음을 부른다.
  useEffect(() => {
    if (next) void fetchNextPage();
  }, [next, had, fetchNextPage]);
  if (!query) return Read.of(undefined);
  if (!left) return now;
  if (!lost || isFetching) return Read.waiting;
  return new Read<never>({ is: "lost", lost: { error, again: () => void fetchNextPage() } });
}

/**
 * 판의 곁에 놓는 작은 것의 값. 없어도 판은 읽을 수 있는 것에만 쓴다. 못 읽으면 `name` 으로 판의 머리 아래에 저절로
 * 적히고, 값은 아직 없는 것과 같다.
 */
export function useExtra<T>(read: Read<T>, name: string): T | undefined {
  return useExtras([read], name)[0];
}

const none = () => undefined;

/** 그런 것 여럿. 읽은 것은 그대로 보이고, 못 읽은 것만 빈다. 저마다 이름이 다르면 읽는 차례대로 준다. */
export function useExtras<T>(
  reads: readonly Read<T>[],
  name: string | readonly string[],
): (T | undefined)[] {
  const said =
    typeof name === "string"
      ? name
      : name.filter((_, at) => reads[at] && isLost(reads[at])).join(" · ");
  useTellLost(said, Read.all(reads).match({ waiting: none, lost: (lost) => lost, read: none }));
  return reads.map((read) => read.match({ waiting: none, lost: none, read: (value) => value }));
}
