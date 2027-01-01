import { expect, test, vi } from "vitest";
import { clientKeeping } from "./client";

const asked = async (error: unknown) => {
  vi.useFakeTimers();
  const ask = vi.fn().mockRejectedValue(error);
  const read = clientKeeping(0)
    .fetchQuery({ queryKey: ["하나"], queryFn: ask })
    .catch(() => {});
  await vi.runAllTimersAsync();
  await read;
  vi.useRealTimers();
  return ask.mock.calls.length;
};
const answered = (status: number) => Object.assign(new Error(), { status });

test("답이 달라질 수 있을 때만, 그리고 오래 기다리지 않았을 때만 한 번 더 읽는다", async () => {
  expect(await asked(new TypeError("끊김"))).toBe(2);
  expect(await asked(answered(503))).toBe(2);
  expect(await asked(answered(429))).toBe(2);
  expect(await asked(answered(404))).toBe(1);
  expect(await asked(answered(504))).toBe(1);
  expect(await asked(new DOMException("", "TimeoutError"))).toBe(1);
});
