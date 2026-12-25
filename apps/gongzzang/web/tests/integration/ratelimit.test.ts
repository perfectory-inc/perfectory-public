import { afterAll, beforeEach, describe, expect, it } from "vitest";
import { checkRate } from "@/lib/ratelimit";
import { __resetDbForTest, getDb } from "@/lib/session/db";
import { emptySessionTables } from "./db";

describe("Postgres sliding window ratelimit", () => {
  beforeEach(async () => {
    await emptySessionTables();
  });

  afterAll(() => __resetDbForTest());

  it("allows up to limit then denies", async () => {
    for (let i = 0; i < 5; i++) {
      const r = await checkRate("login:1.2.3.4", 5, 60, new Headers());
      expect(r.allowed).toBe(true);
      expect(r.remaining).toBe(5 - i - 1);
    }
    const denied = await checkRate("login:1.2.3.4", 5, 60, new Headers());
    expect(denied.allowed).toBe(false);
    expect(denied.remaining).toBe(0);
  });

  it("isolates keys", async () => {
    for (let i = 0; i < 5; i++) await checkRate("a", 5, 60, new Headers());
    const r = await checkRate("b", 5, 60, new Headers());
    expect(r.allowed).toBe(true);
  });

  it("carries a full last window across the boundary", async () => {
    // The day before today's window holds far more than the limit: its weight is above zero until the
    // window's last fraction of a second, so the first request of this window is already over.
    await getDb().query(
      `INSERT INTO rate_limit_window (key, window_start, hits, expires_at)
       SELECT 'web:burst', to_timestamp(floor(extract(epoch FROM now()) / 86400) * 86400 - 86400), 1000000, now() + interval '1 day'`,
    );
    const r = await checkRate("burst", 5, 86400, new Headers());
    expect(r.allowed).toBe(false);
    expect(r.remaining).toBe(0);
  });
});
