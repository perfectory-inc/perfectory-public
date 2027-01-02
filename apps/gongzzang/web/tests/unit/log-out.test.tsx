/** 로그아웃과 탈퇴: 회원이 이 브라우저에 적던 것이 남지 않아요. */

import { cleanup, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { leave, signOutEverywhere } from "@/lib/auth/account";
import { useForgetTogether, useLogOut } from "@/lib/auth/log-out";
import { newDraft } from "@/screens/sell/new-listing";

const DRAFT = newDraft("m");
const EDIT = "gongzzang:listing:l1:3:price";

const written = () => [localStorage.getItem(DRAFT), sessionStorage.getItem(EDIT)];

beforeEach(() => {
  localStorage.clear();
  sessionStorage.clear();
  localStorage.setItem(DRAFT, "적던 것");
  sessionStorage.setItem(EDIT, "고치던 것");
  localStorage.setItem("others", "남의 것");
  vi.spyOn(HTMLFormElement.prototype, "submit").mockImplementation(() => {});
});
afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

it("이 기기에서 로그아웃하면 적던 것을 지워요", () => {
  renderHook(useLogOut).result.current.logOut();
  expect(written()).toEqual([null, null]);
  expect(localStorage.getItem("others")).toBe("남의 것");
  expect(HTMLFormElement.prototype.submit).toHaveBeenCalledTimes(1);
});

it.each([
  ["탈퇴", leave],
  ["모든 기기에서 로그아웃", signOutEverywhere],
])("%s가 되면 지우고, 안 되면 그대로 둬요", async (_, end) => {
  vi.stubGlobal("fetch", async () => new Response(null, { status: 503 }));
  await expect(end()).rejects.toThrow();
  expect(written()).toEqual(["적던 것", "고치던 것"]);
  vi.stubGlobal("fetch", async () => Response.json({ url: "https://gongzzang.invalid/" }));
  await end();
  expect(written()).toEqual([null, null]);
});

it("탈퇴의 답이 늦어도 먼저 그만두지 않아요", async () => {
  vi.useFakeTimers();
  const answer = Response.json({ url: "https://gongzzang.invalid/" });
  vi.stubGlobal("fetch", () => new Promise((done) => setTimeout(() => done(answer), 29_000)));
  const left = leave();
  await vi.advanceTimersByTimeAsync(29_000);
  await expect(left).resolves.toBe("https://gongzzang.invalid/");
});

it("다른 창에서 로그아웃하면 이 창에 고치던 것도 지워요", () => {
  renderHook(useForgetTogether);
  window.dispatchEvent(new StorageEvent("storage", { key: DRAFT }));
  expect(sessionStorage.getItem(EDIT)).toBe("고치던 것");
  window.dispatchEvent(new StorageEvent("storage", { key: "gongzzang:logged-out" }));
  expect(sessionStorage.getItem(EDIT)).toBeNull();
});
