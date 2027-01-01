import { afterAll, describe, expect, it, vi } from "vitest";

// Before the import: what counts reads the clock it finds as it loads.
vi.useFakeTimers();
const { checkRate, isOurLoadTest, LOAD_TOKEN_HEADER } = await import("@/lib/ratelimit");
afterAll(() => void vi.useRealTimers());

const nobody = new Headers();

describe("how many a minute", () => {
  it("lets a key's first ones by, and the next ones only a minute after its first", async () => {
    const ask = () => checkRate("one", 3, nobody);
    expect([ask(), ask(), ask(), ask()]).toEqual([true, true, true, false]);
    await vi.advanceTimersByTimeAsync(59_000);
    expect(ask()).toBe(false);
    await vi.advanceTimersByTimeAsync(2_000);
    expect(ask()).toBe(true);
  });

  it("counts each key by itself", () => {
    expect(checkRate("a", 1, nobody)).toBe(true);
    expect(checkRate("b", 1, nobody)).toBe(true);
    expect(checkRate("a", 1, nobody)).toBe(false);
  });

  it("holds so many keys and forgets first the one that came longest ago", () => {
    const ask = (key: string) => checkRate(key, 1, nobody);
    for (const key of ["quiet", "busy"]) ask(key);
    for (let n = 0; n < 49_999; n += 1) ask(`another ${n}`);
    expect(ask("busy")).toBe(false);
    expect(ask("quiet")).toBe(true);
  });
});

describe("our load test's token", () => {
  const sent = (value: string) => new Headers({ [LOAD_TOKEN_HEADER]: value });

  it("skips the limit only for the configured token", () => {
    expect(isOurLoadTest(sent("secret"), "secret")).toBe(true);
    expect(isOurLoadTest(sent("other"), "secret")).toBe(false);
    expect(isOurLoadTest(nobody, "secret")).toBe(false);
  });

  it("skips nothing with no token configured", () => {
    expect(isOurLoadTest(sent("secret"), undefined)).toBe(false);
    expect(isOurLoadTest(sent(""), "")).toBe(false);
  });
});
