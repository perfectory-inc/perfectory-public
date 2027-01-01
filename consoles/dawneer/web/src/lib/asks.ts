// What every screen asks the services with, around the calls made from their own documents.
import { PlatformError } from "@perfectory/platform";
import type { Pages, Read } from "@perfectory/ui/read";
import type { QueryClient, QueryFunction, QueryKey } from "@tanstack/react-query";

/** Any list of a service's, asked page by page; `next` is what the next is asked by, when the list has its own name for it. */
export const paged = <Page, Key extends QueryKey, At>(
  { queryKey, queryFn }: { queryKey: Key; queryFn?: QueryFunction<Page, Key, At> | symbol },
  next: (page: Page) => At | null | undefined = (page) => (page as { next_page_token?: At | null }).next_page_token,
) => ({
  queryKey,
  // `skipToken` is what the type leaves room for, and a generated list never is.
  queryFn: queryFn as QueryFunction<Page, Key, At>,
  // Nothing beside what the list is asked with.
  initialPageParam: {} as At,
  getNextPageParam: (page: Page) => next(page) ?? undefined,
});

/** Every row of a list, page after page, for what is judged by the whole of it. */
export async function whole<Row>(ask: (page_token?: string) => Promise<{ data: { items: Row[]; next_page_token?: string | null } }>): Promise<Row[]> {
  const rows: Row[] = [];
  let next: string | null | undefined;
  do {
    const { data } = await ask(next ?? undefined);
    rows.push(...data.items);
    next = data.next_page_token;
  } while (next);
  return rows;
}

const none = () => undefined;

/** The pages read so far; none before the first. */
export function pagesOf<Page>(read: Read<Pages<Page>>): readonly Page[] | undefined {
  const all = (pages: readonly Page[]) => pages;
  return read.match<readonly Page[] | undefined>({ waiting: none, lost: none, read: (pages) => pages.match({ whole: all, more: all, lost: all }) });
}

/** The rows read so far. */
export const rowsOf = <Row>(read: Read<Pages<{ items: Row[] }>>): Row[] | undefined => pagesOf(read)?.flatMap(({ items }) => items);

/** What was read, or nothing yet. */
export const readNow = <T>(read: Read<T>): T | undefined => read.match<T | undefined>({ waiting: none, lost: none, read: (value) => value });

/** What is said of a filter, without what is not. */
export const said = <T extends object>(filter: T) =>
  Object.fromEntries(Object.entries(filter).filter(([, value]) => value !== undefined && value !== "")) as { [Name in keyof T]?: NonNullable<T[Name]> };

type Named<Module> = { [Name in keyof Module]: Name extends `${infer Asked}Options` ? (Asked extends `${string}Infinite` ? never : Asked) : never }[keyof Module];
type Asked = Named<
  typeof import("@perfectory/platform/data-catalog/query") &
    typeof import("@perfectory/platform/lineage-review/query") &
    typeof import("@perfectory/platform/listing/query") &
    typeof import("@perfectory/platform/member/query") &
    typeof import("@perfectory/platform/staff-accounts/query")
>;

/** Reads these again, whatever they were asked with: a write may have changed them. */
export const readAgain = (queries: QueryClient, ...asked: Asked[]): Promise<unknown> =>
  Promise.all(asked.map((_id) => queries.invalidateQueries({ queryKey: [{ _id }] })));

/** The key of each write whose answer never came. */
const unanswered = new Map<string, string>();

/** A write that asking again, while no answer came, does once: `ask` sends the key given, and `write` tells it from another. */
export async function once<T>(write: unknown, ask: (key: string) => Promise<{ data: T }>): Promise<T> {
  const which = JSON.stringify(write);
  const key = unanswered.get(which) ?? crypto.randomUUID();
  unanswered.set(which, key);
  try {
    const { data } = await ask(key);
    unanswered.delete(which);
    return data;
  } catch (error) {
    if (error instanceof PlatformError && error.status < 500) unanswered.delete(which);
    throw error;
  }
}
