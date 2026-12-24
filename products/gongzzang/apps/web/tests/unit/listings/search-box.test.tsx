import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, fireEvent, render, screen } from "@testing-library/react";
import { NextIntlClientProvider } from "next-intl";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { SearchBox } from "@/components/listings/search-box";
import koMessages from "@/lib/i18n/ko.json";

const answer = (q: string) => ({
  lots: [{ pnu: "9999900101100120003", place_id: "p1", label: `${q} 1`, matched: "exact" }],
  groups: [],
});
let asked: { q: string | null; signal: AbortSignal; reply: () => void }[] = [];

beforeEach(() => {
  asked = [];
  vi.useFakeTimers();
  vi.stubGlobal("fetch", (url: URL, { signal }: { signal: AbortSignal }) => {
    const q = url.searchParams.get("q");
    return new Promise((resolve, reject) => {
      signal.addEventListener("abort", () => reject(signal.reason));
      asked.push({ q, signal, reply: () => resolve(Response.json(answer(q ?? ""))) });
    });
  });
  render(
    <NextIntlClientProvider locale="ko" messages={koMessages}>
      <QueryClientProvider client={new QueryClient()}>
        <SearchBox onChoose={() => {}} placeholder="주소" empty="없음" />
      </QueryClientProvider>
    </NextIntlClientProvider>,
  );
});
afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

const wait = (ms: number) => act(() => vi.advanceTimersByTimeAsync(ms));
async function type(states: string[], pause: number) {
  for (const value of states) {
    fireEvent.change(screen.getByRole("combobox"), { target: { value } });
    await wait(pause);
  }
}

it("글자를 조합하는 동안 덜 된 낱자로는 묻지 않고, 새로 물으면 앞 물음을 끊어요", async () => {
  await type(["ㄱ", "가", "갓", "가사", "가상", "가상ㄷ", "가상도", "가상동"], 350);
  expect(asked.map(({ q }) => q)).toEqual(["ㄱ", "가", "갓", "가사", "가상", "가상도", "가상동"]);
  expect(asked.map(({ signal }) => signal.aborted)).toEqual([...Array(6).fill(true), false]);
});

it("이어서 치면 멈춘 뒤 한 번만 물어요", async () => {
  await type(["가", "가사", "가상"], 60);
  expect(asked).toHaveLength(0);
  await wait(300);
  expect(asked.map(({ q }) => q)).toEqual(["가상"]);
});

it("새 답이 올 때까지 앞 목록을 두고, 칸을 비우면 남기지 않아요", async () => {
  await type(["가상"], 300);
  asked[0]?.reply();
  await wait(0);
  expect(screen.getByRole("button", { name: "가상 1" })).toBeDefined();
  await type(["가상동"], 300);
  expect(asked).toHaveLength(2);
  expect(screen.getByRole("button", { name: "가상 1" })).toBeDefined();
  asked[1]?.reply();
  await wait(0);
  expect(screen.queryByRole("button", { name: "가상 1" })).toBeNull();
  expect(screen.getByRole("button", { name: "가상동 1" })).toBeDefined();
  await type(["", "합성"], 300);
  expect(screen.queryByRole("button", { name: "가상동 1" })).toBeNull();
});
