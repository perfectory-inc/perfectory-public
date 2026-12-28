import { act, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { useConversationNews } from "./news";

class Source extends EventTarget {
  static all: Source[] = [];
  closed = false;
  constructor(readonly address: string) {
    super();
    Source.all.push(this);
  }
  close() {
    this.closed = true;
  }
  says(type: string, data = "{}", lastEventId = "") {
    act(() => void this.dispatchEvent(new MessageEvent(type, { data, lastEventId })));
  }
}
const seen = (hidden: boolean) => {
  vi.spyOn(document, "hidden", "get").mockReturnValue(hidden);
  act(() => void document.dispatchEvent(new Event("visibilitychange")));
};

beforeEach(() => {
  Source.all = [];
  vi.stubGlobal("EventSource", Source);
});
afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

const newest = () => Source.all.at(-1) as Source;
const passes = (ms: number) => act(() => void vi.advanceTimersByTime(ms));

it("is heard from its first word, and says which conversation changed and what it is now", () => {
  const onNews = vi.fn();
  const { result, unmount } = renderHook(() => useConversationNews("/news", onNews));
  expect([newest().address, result.current]).toEqual(["/news", false]);

  newest().says("again");
  expect(result.current).toBe(true);
  newest().says("conversation", '{"conversation_id":"one","now":{"unread":1}}');
  newest().says("still");
  expect(onNews.mock.calls).toEqual([[], ["one", { unread: 1 }]]);

  unmount();
  expect(newest().closed).toBe(true);
});

it("hears nothing while the tab is hidden, and says how far it heard when it is seen", () => {
  const { result } = renderHook(() => useConversationNews("/news", () => {}));
  newest().says("again", "{}", "7");
  seen(true);
  expect([Source.all.length, newest().closed, result.current]).toEqual([1, true, false]);
  seen(false);
  expect([Source.all.length, newest().address]).toEqual([2, "/news?last_event_id=7"]);
});

it("comes back at a moment of its own once it is cut off, and nobody asks by themselves meanwhile", () => {
  vi.useFakeTimers();
  const random = vi.spyOn(Math, "random").mockReturnValue(0.5);
  const onNews = vi.fn();
  const { result, unmount } = renderHook(() => useConversationNews("/news", onNews));
  newest().says("still", "{}", "7");

  newest().says("error");
  passes(14_000);
  expect([Source.all.length, newest().closed]).toEqual([1, true]);
  passes(1_000);
  expect([Source.all.length, newest().address]).toEqual([2, "/news?last_event_id=7"]);
  // Refused by a server that is being replaced, it is tried again.
  random.mockReturnValue(0.1);
  newest().says("error");
  passes(3_000);
  expect([Source.all.length, result.current]).toEqual([3, true]);
  newest().says("still", "{}", "8");
  passes(39_000);
  expect([Source.all.length, result.current]).toEqual([3, true]);
  expect(onNews).not.toHaveBeenCalled();

  newest().says("error");
  unmount();
  passes(60_000);
  expect(Source.all.length).toBe(3);
});

it("opens the next at once when one is over by itself", () => {
  vi.useFakeTimers();
  renderHook(() => useConversationNews("/news", () => {}));
  newest().says("over", "{}", "");
  passes(1_000);
  expect(Source.all.length).toBe(2);
});

it("is not heard when it was refused from the start, nor once it was silent too long", () => {
  vi.useFakeTimers();
  vi.spyOn(Math, "random").mockReturnValue(0.5);
  const { result } = renderHook(() => useConversationNews("/news", () => {}));
  newest().says("error");
  expect(result.current).toBe(false);

  passes(15_000);
  newest().says("still", "{}", "7");
  expect(result.current).toBe(true);
  // Still open by its own word: it is opened again.
  passes(40_000);
  expect([result.current, Source.all.length]).toEqual([false, 3]);
});
