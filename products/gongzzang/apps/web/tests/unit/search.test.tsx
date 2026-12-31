/** 치는 대로 찾는 일: 언제 묻고, 앞 물음을 언제 끊고, 무엇을 보이는가. */

import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, renderHook } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { useSearch } from "@/lib/search/use-search";
import { said } from "../show";

const answer = (q: string) => ({
  lots: [{ pnu: "9999900101100120003", place_id: "p1", label: `${q} 1`, matched: "exact" }],
  groups: [],
});
let asked: { q: string; signal: AbortSignal; reply: () => void }[] = [];
let search: { current: ReturnType<typeof useSearch> };

beforeEach(() => {
  asked = [];
  vi.useFakeTimers();
  vi.stubGlobal("fetch", (url: URL, { signal }: { signal: AbortSignal }) => {
    const q = url.searchParams.get("q") ?? "";
    return new Promise((resolve, reject) => {
      signal.addEventListener("abort", () => reject(signal.reason));
      asked.push({ q, signal, reply: () => resolve(Response.json(answer(q))) });
    });
  });
  const client = new QueryClient();
  search = renderHook(() => useSearch(), {
    wrapper: ({ children }: { children: ReactNode }) => (
      <QueryClientProvider client={client}>{children}</QueryClientProvider>
    ),
  }).result;
});
afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

const wait = (ms: number) => act(() => vi.advanceTimersByTimeAsync(ms));
async function type(states: string[], pause: number) {
  for (const text of states) {
    act(() => search.current.setText(text));
    await wait(pause);
  }
}
const shown = () => {
  const found = said(search.current.found);
  return typeof found === "object" ? found.lots.map(({ label }) => label) : found;
};

it("글자를 조합하는 동안 덜 된 낱자로는 묻지 않고, 새로 물으면 앞 물음을 끊어요", async () => {
  await type(["ㄱ", "가", "갓", "가사", "가상", "가상ㄷ", "가상도", "가상동"], 350);
  expect(asked.map(({ q }) => q)).toEqual(["ㄱ", "가", "갓", "가사", "가상", "가상도", "가상동"]);
  expect(asked.map(({ signal }) => signal.aborted)).toEqual([...Array(6).fill(true), false]);
});

it("이어서 치면 멈춘 뒤 한 번만 물어요", async () => {
  await type(["가", "가사", "가상"], 60);
  expect(asked).toHaveLength(0);
  expect(search.current.loading).toBe(true);
  await wait(300);
  expect(asked.map(({ q }) => q)).toEqual(["가상"]);
});

it("새 답이 올 때까지 앞 목록을 두고, 칸을 비우면 남기지 않아요", async () => {
  await type(["가상"], 300);
  asked[0]?.reply();
  await wait(0);
  expect(shown()).toEqual(["가상 1"]);
  await type(["가상동"], 300);
  expect(shown()).toEqual(["가상 1"]);
  asked[1]?.reply();
  await wait(0);
  expect(shown()).toEqual(["가상동 1"]);
  await type([""], 300);
  expect(shown()).toBeUndefined();
});
