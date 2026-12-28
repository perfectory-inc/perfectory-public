import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { letMapRest } from "@/lib/map/listing-map-runtime";

const heard = new Map<string, () => void>();
const setRenderWorldCopies = vi.fn();
let stop = () => {};

beforeEach(() => {
  vi.useFakeTimers();
  setRenderWorldCopies.mockClear();
  const on = (event: string, handler: () => void) => heard.set(event, handler);
  stop = letMapRest({ on, getRenderWorldCopies: () => true, setRenderWorldCopies } as object);
});
afterEach(() => vi.useRealTimers());

it("has the tiles looked over once, after the last of them came", () => {
  heard.get("moveend")?.();
  vi.advanceTimersByTime(200);
  heard.get("sourcedata")?.();
  vi.advanceTimersByTime(200);
  expect(setRenderWorldCopies).not.toHaveBeenCalled();
  vi.advanceTimersByTime(5_000);
  // What was set is set again: the map looks the same.
  expect(setRenderWorldCopies.mock.calls).toEqual([[true]]);
});

it("asks nothing of a map that is gone", () => {
  heard.get("moveend")?.();
  stop();
  vi.advanceTimersByTime(5_000);
  expect(setRenderWorldCopies).not.toHaveBeenCalled();
});
