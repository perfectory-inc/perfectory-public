import { describe, expect, it, vi } from "vitest";

// The check reads no window: the database stays out of it.
vi.mock("@/lib/session/db", () => ({ getDb: vi.fn() }));

const { isOurLoadTest, LOAD_TOKEN_HEADER } = await import("@/lib/ratelimit");

describe("our load test's token", () => {
  const sent = (value?: string) =>
    new Headers(value === undefined ? {} : { [LOAD_TOKEN_HEADER]: value });

  it("skips the limit only for the configured token", async () => {
    expect(await isOurLoadTest(sent("secret"), "secret")).toBe(true);
    expect(await isOurLoadTest(sent("other"), "secret")).toBe(false);
    expect(await isOurLoadTest(sent(), "secret")).toBe(false);
  });

  it("skips nothing with no token configured", async () => {
    expect(await isOurLoadTest(sent("secret"), undefined)).toBe(false);
    expect(await isOurLoadTest(sent(""), "")).toBe(false);
  });
});
