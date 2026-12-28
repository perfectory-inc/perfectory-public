import { act, cleanup, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { useSaysTyping, useTyped, useTyping } from "./typing";

type Heard = { at?: number; theirs?: number };

beforeEach(() => void vi.useFakeTimers());
afterEach(() => {
  cleanup();
  vi.useRealTimers();
});
const passes = (ms: number) => act(() => void vi.advanceTimersByTime(ms));

it("holds for six seconds after it was last heard, each conversation by itself", () => {
  const { result } = renderHook(useTyped);
  const hear = (id: string) => act(() => result.current[1](id));
  const typed = () => [...result.current[0].keys()];
  hear("one");
  passes(3_000);
  hear("one");
  hear("two");
  passes(5_000);
  expect(typed()).toEqual(["one", "two"]);
  passes(1_000);
  expect(typed()).toEqual([]);
});

it("is over with a message of theirs, in the same drawing, until they are heard again", () => {
  const drawn: boolean[] = [];
  const { rerender } = renderHook(({ at, theirs }: Heard) => drawn.push(useTyping(at, theirs)), {
    initialProps: { theirs: 1 } as Heard,
  });
  const draws = (now: Heard) => {
    drawn.length = 0;
    rerender(now);
    return drawn;
  };
  expect(draws({ at: 10, theirs: 1 }).at(-1)).toBe(true);
  expect(draws({ at: 10, theirs: 2 })).toEqual([false]);
  expect(draws({ at: 20, theirs: 2 }).at(-1)).toBe(true);
  expect(draws({ theirs: 2 }).at(-1)).toBe(false);
});

it("says that its person types once in three seconds, and nothing when there are no words or it fails", () => {
  const say = vi.fn().mockRejectedValue(new Error("offline"));
  const { result } = renderHook(() => useSaysTyping(say));
  for (const text of ["", " ", "a", "ab"]) result.current(text);
  expect(say).toHaveBeenCalledTimes(1);
  passes(2_900);
  result.current("abc");
  expect(say).toHaveBeenCalledTimes(1);
  passes(100);
  result.current("abcd");
  expect(say).toHaveBeenCalledTimes(2);
});
