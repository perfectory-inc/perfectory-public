import { PlatformError } from "@perfectory/platform";
import { expect, it, vi } from "vitest";

import { once } from "./asks";

it("asks an unanswered write again under the same key, and an answered one under a new one", async () => {
  const ask = vi
    .fn()
    .mockRejectedValueOnce(new Error("lost"))
    .mockRejectedValueOnce(new PlatformError(503, undefined, undefined))
    .mockResolvedValueOnce({ data: "done" })
    .mockRejectedValueOnce(new PlatformError(409, undefined, undefined))
    .mockResolvedValue({ data: "done" });
  for (const _ of [1, 2, 3, 4, 5]) await once(["step", 3], ask).catch(() => {});
  await once(["step", 4], ask);
  const [lost, failed, done, refused, next, another] = ask.mock.calls.map(([key]) => key);
  expect([failed, done]).toEqual([lost, lost]);
  expect(new Set([done, refused, next, another]).size).toBe(4);
});
