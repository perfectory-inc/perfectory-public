import { afterEach, expect, it, vi } from "vitest";
import { loadNaverMaps } from "@/lib/naver-maps";

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

it("a map SDK that never came is asked for again by the next map", async () => {
  vi.useFakeTimers();
  const first = expect(loadNaverMaps()).rejects.toThrow();
  await vi.advanceTimersByTimeAsync(10_000);
  await first;

  const sdk = { maps: {} };
  vi.stubGlobal("naver", sdk);
  await expect(loadNaverMaps()).resolves.toBe(sdk);
});
