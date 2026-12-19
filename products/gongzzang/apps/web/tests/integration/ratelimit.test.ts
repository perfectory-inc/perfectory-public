import { afterAll, beforeEach, describe, expect, it } from "vitest";
import { checkRate } from "@/lib/ratelimit";
import { __resetDbForTest } from "@/lib/session/db";
import { emptySessionTables } from "./db";

describe("Postgres fixed window ratelimit", () => {
  beforeEach(async () => {
    await emptySessionTables();
  });

  afterAll(() => __resetDbForTest());

  it("allows up to limit then denies", async () => {
    for (let i = 0; i < 5; i++) {
      const r = await checkRate("login:1.2.3.4", 5, 60);
      expect(r.allowed).toBe(true);
      expect(r.remaining).toBe(5 - i - 1);
    }
    const denied = await checkRate("login:1.2.3.4", 5, 60);
    expect(denied.allowed).toBe(false);
    expect(denied.remaining).toBe(0);
  });

  it("isolates keys", async () => {
    for (let i = 0; i < 5; i++) await checkRate("a", 5, 60);
    const r = await checkRate("b", 5, 60);
    expect(r.allowed).toBe(true);
  });
});
