import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { rebuildWhenLost } from "@/lib/map/listing-map-runtime";

describe("a map that lost its drawing", () => {
  const canvas = document.createElement("canvas");
  const [again, giveUp] = [vi.fn(), vi.fn()];
  const hide = (hidden: boolean) => {
    vi.spyOn(document, "hidden", "get").mockReturnValue(hidden);
    document.dispatchEvent(new Event("visibilitychange"));
  };
  const lose = () => canvas.dispatchEvent(new Event("webglcontextlost"));
  let stop = () => {};

  beforeEach(() => {
    vi.useFakeTimers();
    stop = rebuildWhenLost({ getCanvas: () => canvas }, again, giveUp);
    vi.advanceTimersByTime(60_000);
  });
  afterEach(() => {
    stop();
    vi.useRealTimers();
    vi.restoreAllMocks();
    vi.clearAllMocks();
  });

  it("is built again, once", () => {
    lose();
    lose();
    expect(again).toHaveBeenCalledOnce();
  });

  it("waits until the page is seen", () => {
    hide(true);
    lose();
    expect(again).not.toHaveBeenCalled();
    hide(false);
    hide(false);
    expect(again).toHaveBeenCalledOnce();
  });

  it("is left to the visitor when it is lost as soon as it is built", () => {
    stop();
    stop = rebuildWhenLost({ getCanvas: () => canvas }, again, giveUp);
    lose();
    expect(again).not.toHaveBeenCalled();
    expect(giveUp).toHaveBeenCalledOnce();
  });

  it("asks for nothing once it is gone", () => {
    stop();
    lose();
    expect(again).not.toHaveBeenCalled();
  });
});
