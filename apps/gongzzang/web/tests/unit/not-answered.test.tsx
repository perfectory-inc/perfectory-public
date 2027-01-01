/** 답이 오지 않을 때: 끝없이 기다리지 않고, 적던 글은 남아요. */

import { PlatformError } from "@perfectory/platform";
import { onlineManager, QueryClientProvider, useQuery } from "@tanstack/react-query";
import { act, cleanup, renderHook, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { publicRead, ReadError } from "@/lib/http/public-read";
import { useKeptText } from "@/lib/kept-text";
import { makeQueryClient } from "@/lib/query";

const LATE = new DOMException("late", "TimeoutError");

beforeEach(() => sessionStorage.clear());
afterEach(() => {
  cleanup();
  onlineManager.setOnline(true);
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

const reading = (queryFn: () => Promise<unknown>) => {
  const client = makeQueryClient();
  return renderHook(() => useQuery({ queryKey: ["read"], queryFn, retryDelay: 0 }), {
    wrapper: ({ children }) => (
      <QueryClientProvider client={client}>{children}</QueryClientProvider>
    ),
  }).result;
};

it("인터넷이 끊겨 있으면 바로 못 읽었다고 하고, 이어지면 저절로 다시 읽어요", async () => {
  onlineManager.setOnline(false);
  const read = vi.fn().mockRejectedValue(new TypeError("Failed to fetch"));
  const result = reading(read);
  await waitFor(() => expect(result.current.isError).toBe(true));
  read.mockResolvedValue("답");
  act(() => onlineManager.setOnline(true));
  await waitFor(() => expect(result.current.data).toBe("답"));
});

it.each([
  ["한 번 못 읽은 것은 다시 읽어 봐요", new PlatformError(502, undefined, {}), 2],
  ["거절한 것은 다시 물어도 같아요", new ReadError("parcel", 403), 1],
  ["너무 잦다고 한 것은 조금 뒤에 다시 물어요", new ReadError("parcel", 429), 2],
  ["우리 서버가 오래 기다린 것은 또 기다리지 않아요", new PlatformError(504, undefined, {}), 1],
  ["공개 자료를 오래 기다린 것도 그래요", LATE, 1],
])("%s", async (_, error, times) => {
  const read = vi.fn().mockRejectedValue(error);
  const result = reading(read);
  await waitFor(() => expect(result.current.isError).toBe(true));
  expect(read).toHaveBeenCalledTimes(times);
});

it("공개 자료는 정한 시간까지만 기다리고, 부른 쪽이 그만두면 바로 그만둬요", async () => {
  const late = new AbortController();
  vi.spyOn(AbortSignal, "timeout").mockReturnValue(late.signal);
  vi.stubGlobal(
    "fetch",
    (_: string, { signal }: { signal: AbortSignal }) =>
      new Promise((_, no) => signal.addEventListener("abort", () => no(signal.reason))),
  );
  const caller = new AbortController();
  const left = publicRead("https://gongzzang.invalid/", { signal: caller.signal });
  caller.abort(new Error("left"));
  await expect(left).rejects.toThrow("left");
  const waits = publicRead("https://gongzzang.invalid/", { signal: new AbortController().signal });
  late.abort(LATE);
  await expect(waits).rejects.toBe(LATE);
});

it("적던 글은 다른 화면에 다녀와도 남고, 비우면 남지 않아요", () => {
  const box = () => renderHook(() => useKeptText("gongzzang:talk:c"));
  const first = box();
  act(() => first.result.current[1]("아직 안 보낸 글"));
  first.unmount();
  const again = box();
  expect(again.result.current[0]).toBe("아직 안 보낸 글");
  act(() => again.result.current[1](""));
  expect(sessionStorage.getItem("gongzzang:talk:c")).toBeNull();
});
