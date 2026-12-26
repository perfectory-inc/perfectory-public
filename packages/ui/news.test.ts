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
  says(type: string, data = "{}") {
    act(() => void this.dispatchEvent(new MessageEvent(type, { data })));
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
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

it("is heard from its first word until it breaks, and says which conversation changed", () => {
  const onNews = vi.fn();
  const { result, unmount } = renderHook(() => useConversationNews("/news", onNews));
  const [source] = Source.all;
  expect([source?.address, result.current]).toEqual(["/news", false]);

  source?.says("again");
  expect(result.current).toBe(true);
  source?.says("conversation", '{"conversation_id":"one"}');
  expect(onNews.mock.calls).toEqual([[], ["one"]]);

  source?.says("error");
  expect(result.current).toBe(false);
  source?.says("again");
  expect(result.current).toBe(true);

  unmount();
  expect(source?.closed).toBe(true);
});

it("hears nothing while the tab is hidden, and starts over when it is seen", () => {
  const { result } = renderHook(() => useConversationNews("/news", () => {}));
  Source.all[0]?.says("again");
  seen(true);
  expect([Source.all.length, Source.all[0]?.closed, result.current]).toEqual([1, true, false]);
  seen(false);
  expect(Source.all.length).toBe(2);
});
