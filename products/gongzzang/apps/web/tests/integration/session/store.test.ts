import { afterAll, beforeEach, describe, expect, it } from "vitest";
import { __resetRedisForTest, getRedis } from "@/lib/session/redis";
import {
  createSession,
  deleteSession,
  getSession,
  replaceSessionIfCurrent,
  type SessionData,
  takeSession,
} from "@/lib/session/store";

const sample: SessionData = {
  sub: "user-uuid-1",
  jti: "jti-1",
  roles: [],
  access_token: "at-1",
  refresh_token: "rt-1",
  id_token: "it-1",
  exp: Math.floor(Date.now() / 1000) + 300,
};

describe("SessionStore (Redis)", () => {
  beforeEach(async () => {
    // db 1 — isolated from single-flight tests (db 2) for parallel vitest workers
    await getRedis().select(1);
    await getRedis().flushdb();
  });

  afterAll(() => {
    __resetRedisForTest();
  });

  it("createSession returns 32-byte hex sid + persists in Redis", async () => {
    const sid = await createSession(sample, 300);
    expect(sid).toMatch(/^[0-9a-f]{64}$/);
    const got = await getSession(sid);
    expect(got).toEqual(sample);
  });

  it("getSession returns null for unknown sid", async () => {
    const got = await getSession("nope");
    expect(got).toBeNull();
  });

  it("deleteSession removes the entry", async () => {
    const sid = await createSession(sample, 300);
    await deleteSession(sid);
    expect(await getSession(sid)).toBeNull();
  });

  const next: SessionData = {
    ...sample,
    jti: "jti-2",
    access_token: "at-2",
    exp: sample.exp + 300,
  };

  it("replaceSessionIfCurrent overwrites the session it read + extends TTL", async () => {
    const sid = await createSession(sample, 300);
    expect(await replaceSessionIfCurrent(sid, "jti-1", next, 900)).toBe(true);
    expect((await getSession(sid))?.jti).toBe("jti-2");
    expect(await getRedis().ttl(`session:${sid}`)).toBeGreaterThan(300);
  });

  // 보안 감사 run-1 NV-19 (W125): refresh 가 발급자를 기다리는 동안 로그아웃이 세션을 가져갔다.
  it("a refresh that finishes after logout does not bring the session back", async () => {
    const sid = await createSession(sample, 300);
    const current = await getSession(sid); // refresh 가 시작할 때 읽은 세션
    expect((await takeSession(sid))?.jti).toBe("jti-1"); // 로그아웃
    expect(await replaceSessionIfCurrent(sid, current?.jti ?? "", next, 900)).toBe(false);
    expect(await getSession(sid)).toBeNull();
    expect(await getRedis().exists(`session:${sid}`)).toBe(0);
  });

  it("replaceSessionIfCurrent refuses a session another refresh already replaced", async () => {
    const sid = await createSession(sample, 300);
    expect(await replaceSessionIfCurrent(sid, "jti-1", next, 300)).toBe(true);
    const stale: SessionData = { ...sample, jti: "jti-3", access_token: "at-3" };
    expect(await replaceSessionIfCurrent(sid, "jti-1", stale, 300)).toBe(false);
    expect((await getSession(sid))?.jti).toBe("jti-2");
  });

  it("takeSession reads and deletes in one step", async () => {
    const sid = await createSession(sample, 300);
    expect(await takeSession(sid)).toEqual(sample);
    expect(await takeSession(sid)).toBeNull();
  });

  it("getSession returns null on corrupted JSON", async () => {
    await getRedis().set("session:bad-sid", "{not valid json", "EX", 300);
    const got = await getSession("bad-sid");
    expect(got).toBeNull();
  });

  it("getSession returns null on missing fields", async () => {
    await getRedis().set("session:partial-sid", JSON.stringify({ sub: "u1" }), "EX", 300);
    const got = await getSession("partial-sid");
    expect(got).toBeNull();
  });
});
