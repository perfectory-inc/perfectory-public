import { act, cleanup, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { useConversationNews } from "./news";

/** A stream that was opened, and what its service says on it. */
interface Opened {
  readonly since: string;
  readonly signal: AbortSignal;
  readonly says: (type: string, data?: string, id?: string) => Promise<void>;
  readonly writes: (piece: string) => Promise<void>;
  readonly breaks: () => Promise<void>;
}
let all: Opened[];
const open = async (since: string, signal: AbortSignal): Promise<Response> => {
  let out: ReadableStreamDefaultController<Uint8Array> | undefined;
  const body = new ReadableStream<Uint8Array>({
    start: (its) => {
      out = its;
    },
  });
  const gone = new DOMException("", "AbortError");
  signal.addEventListener("abort", () => out?.error(gone));
  const writes = (piece: string) =>
    act(async () => {
      out?.enqueue(new TextEncoder().encode(piece));
      await vi.advanceTimersByTimeAsync(0);
    });
  all.push({
    since,
    signal,
    writes,
    says: (type, data = "{}", id = "") =>
      writes(`event: ${type}\ndata: ${data}\n${id && `id: ${id}\n`}\n`),
    breaks: () =>
      act(async () => {
        out?.error(new TypeError("network error"));
        await vi.advanceTimersByTimeAsync(0);
      }),
  });
  return new Response(body);
};
const passes = (ms: number) => act(async () => void (await vi.advanceTimersByTimeAsync(ms)));
const seen = async (hidden: boolean) => {
  vi.spyOn(document, "hidden", "get").mockReturnValue(hidden);
  document.dispatchEvent(new Event("visibilitychange"));
  await passes(0);
};
const newest = () => all.at(-1) as Opened;
const hears = async (
  onNews: Parameters<typeof useConversationNews>[1] = () => {},
  by = open,
  onTyping?: (conversation: string) => void,
  keptMs?: number,
) => {
  const screen = renderHook(() => useConversationNews(by, onNews, onTyping, keptMs));
  await passes(0);
  return screen;
};

beforeEach(() => {
  all = [];
  vi.useFakeTimers();
});
afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.restoreAllMocks();
});

it("is heard from its first word, and says which conversation changed and what it is now", async () => {
  const onNews = vi.fn();
  const onTyping = vi.fn();
  const { result, unmount } = await hears(onNews, open, onTyping);
  expect([newest().since, result.current]).toEqual(["?read_ms_ago=0", false]);

  await newest().says("again");
  expect(result.current).toBe(true);
  await newest().says("conversation", '{"conversation_id":"one","now":{"text":"a: b"}}');
  await newest().says("still");
  await newest().says("typing", '{"conversation_id":"two"}');
  const read = { mine: false, number: 3 };
  await newest().says("conversation", JSON.stringify({ conversation_id: "two", read }));
  expect(onNews.mock.calls).toEqual([
    [],
    ["one", { text: "a: b" }, undefined],
    ["two", undefined, read],
  ]);
  expect(onTyping.mock.calls).toEqual([["two"]]);

  unmount();
  expect(newest().signal.aborted).toBe(true);
});

it("hears events however they are cut up on their way", async () => {
  const onNews = vi.fn();
  await hears(onNews);
  await newest().writes("event: aga");
  expect(onNews).not.toHaveBeenCalled();
  await newest().writes(
    'in\ndata: {}\nid: 1\n\nevent: conversation\ndata: {"conversation_id":"one"}\nid: 2\n',
  );
  await newest().writes('\nevent: conversation\ndata: {"conversation_id":"two"}\nid: 3\n\n');
  expect(onNews.mock.calls.map(([which]) => which)).toEqual([undefined, "one", "two"]);
});

it("hears nothing while the tab is hidden, and says how far it heard when it is seen", async () => {
  const { result } = await hears();
  await newest().says("again", "{}", "7");
  await seen(true);
  expect([all.length, newest().signal.aborted, result.current]).toEqual([1, true, false]);
  await seen(false);
  expect([all.length, newest().since]).toEqual([2, "?last_event_id=7"]);
});

it("comes back at a moment of its own once it is cut off, and nobody asks by themselves meanwhile", async () => {
  const random = vi.spyOn(Math, "random").mockReturnValue(0.5);
  const onNews = vi.fn();
  const { result, unmount } = await hears(onNews);
  await newest().says("still", "{}", "7");

  await newest().breaks();
  await passes(14_000);
  expect(all.length).toBe(1);
  await passes(1_000);
  expect([all.length, newest().since]).toEqual([2, "?last_event_id=7"]);
  // Cut off again by a server that is being replaced, it is tried again.
  random.mockReturnValue(0.1);
  await newest().breaks();
  await passes(3_000);
  expect([all.length, result.current]).toEqual([3, true]);
  await newest().says("still", "{}", "8");
  await passes(39_000);
  expect([all.length, result.current]).toEqual([3, true]);
  expect(onNews).not.toHaveBeenCalled();

  await newest().breaks();
  unmount();
  await passes(60_000);
  expect(all.length).toBe(3);
});

it("opens the next at once when one is over by itself", async () => {
  await hears();
  await newest().says("over");
  await passes(1_000);
  expect(all.length).toBe(2);
});

it("is not heard when it was refused from the start, nor once it was silent too long", async () => {
  vi.spyOn(Math, "random").mockReturnValue(0.5);
  let refused = 0;
  const said: string[] = [];
  const answers = [
    async () => new Response("event: again\ndata: {}\n\n", { status: 429 }),
    () => Promise.reject(new Error("nobody is signed in")),
  ];
  const by = (since: string, signal: AbortSignal) => {
    said.push(since);
    const answer = answers[refused++];
    return answer ? answer() : open(since, signal);
  };
  const { result } = await hears(undefined, by, undefined, 30_000);
  await passes(15_000);
  expect([refused, result.current]).toEqual([2, false]);

  await passes(15_000);
  // Let in late, it says from when on it knows nothing: what changed meanwhile is told, and nothing is missed.
  expect(said).toEqual([30_000, 45_000, 60_000].map((ago) => `?read_ms_ago=${ago}`));
  await newest().says("still", "{}", "7");
  expect(result.current).toBe(true);
  // Still open by its own word: it is opened again.
  await passes(40_000);
  expect([result.current, all.length]).toEqual([false, 2]);
});
