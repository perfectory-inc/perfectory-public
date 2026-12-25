import { afterAll, beforeEach, describe, expect, it } from "vitest";
import { __resetDbForTest, getDb } from "@/lib/session/db";
import {
  createSession,
  deleteSession,
  getSession,
  replaceSessionIfCurrent,
  type SessionData,
  takeSession,
} from "@/lib/session/store";
import { sweepExpired } from "@/lib/session/sweep";
import { emptySessionTables, sessionTtlSec } from "../db";

const sample: SessionData = {
  sub: "user-uuid-1",
  jti: "jti-1",
  roles: [],
  access_token: "at-1",
  refresh_token: "rt-1",
  id_token: "it-1",
  exp: Math.floor(Date.now() / 1000) + 300,
};

describe("SessionStore (Postgres)", () => {
  beforeEach(async () => {
    await emptySessionTables();
  });

  afterAll(async () => {
    await __resetDbForTest();
  });

  it("createSession returns 32-byte hex sid + persists the row", async () => {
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
    expect(await sessionTtlSec(sid)).toBeGreaterThan(300);
  });

  // 보안 감사 run-1 NV-19 (W125): refresh 가 발급자를 기다리는 동안 로그아웃이 세션을 가져갔다.
  it("a refresh that finishes after logout does not bring the session back", async () => {
    const sid = await createSession(sample, 300);
    const current = await getSession(sid); // refresh 가 시작할 때 읽은 세션
    expect((await takeSession(sid))?.jti).toBe("jti-1"); // 로그아웃
    expect(await replaceSessionIfCurrent(sid, current?.jti ?? "", next, 900)).toBe(false);
    expect(await getSession(sid)).toBeNull();
    expect(await sessionTtlSec(sid)).toBeNull();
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

  it("getSession returns null on a row that is not a session", async () => {
    await getDb().query(
      "INSERT INTO web_session (sid, data, expires_at) VALUES ('bad-sid', '\"not a session\"', now() + interval '5 minutes')",
    );
    expect(await getSession("bad-sid")).toBeNull();
  });

  it("getSession returns null on missing fields", async () => {
    await getDb().query(
      "INSERT INTO web_session (sid, data, expires_at) VALUES ('partial-sid', $1, now() + interval '5 minutes')",
      [{ sub: "u1" }],
    );
    expect(await getSession("partial-sid")).toBeNull();
  });

  it("an expired session reads as absent and logout takes nothing", async () => {
    await getDb().query(
      "INSERT INTO web_session (sid, data, expires_at) VALUES ('old-sid', $1, now() - interval '1 second')",
      [sample],
    );
    expect(await getSession("old-sid")).toBeNull();
    expect(await replaceSessionIfCurrent("old-sid", "jti-1", sample, 300)).toBe(false);
    expect(await takeSession("old-sid")).toBeNull();
  });

  it("sweeps the expired rows alone", async () => {
    const sid = await createSession(sample, 300);
    await getDb().query(
      "INSERT INTO web_session (sid, data, expires_at) VALUES ('old-sid', $1, now() - interval '1 second')",
      [sample],
    );
    await sweepExpired();
    const { rows } = await getDb().query<{ sid: string }>("SELECT sid FROM web_session");
    expect(rows).toEqual([{ sid }]);
  });
});
