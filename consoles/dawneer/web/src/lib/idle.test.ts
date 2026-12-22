import { describe, expect, it } from "vitest";

import { nextLook } from "./idle";

describe("nextLook", () => {
  it("looks again when the warning is due, then often enough to see the end, then no more", () => {
    expect(nextLook(1800)).toBe(1_680_000);
    expect(nextLook(120)).toBe(15_000);
    expect(nextLook(3)).toBe(4_000);
    expect(nextLook(0)).toBe(1_000);
    expect(nextLook(undefined)).toBe(false);
  });
});
