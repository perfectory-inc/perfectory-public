// @vitest-environment node

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const deleteSession = vi.hoisted(() => vi.fn());
const refreshSessionTokens = vi.hoisted(() => vi.fn());

vi.mock("next/headers", () => ({ cookies: async () => ({ get: () => ({ value: "sid_1" }) }) }));
vi.mock("@/lib/session/store", () => ({ deleteSession }));
vi.mock("@/lib/session/refresh", () => ({ refreshSessionTokens }));

const { createMemberApi } = await import("@/lib/session/member-api");

const session = {
  sub: "user_1",
  jti: "jti_old",
  roles: [],
  access_token: "at_old",
  refresh_token: "rt",
  id_token: "it",
  exp: 4_102_444_800,
};

describe("member API", () => {
  /** The API that takes `accepted` alone; each call it saw, as its token and body. */
  const seen: string[] = [];
  let accepted = "";

  beforeEach(() => {
    seen.length = 0;
    deleteSession.mockReset();
    refreshSessionTokens.mockReset();
    refreshSessionTokens.mockResolvedValue({ ...session, jti: "jti_new", access_token: "at_new" });
    vi.stubGlobal("fetch", async (request: Request) => {
      const token = request.headers.get("authorization");
      seen.push(`${token} ${await request.text()}`);
      return new Response("{}", { status: token === `Bearer ${accepted}` ? 200 : 401 });
    });
  });

  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it("sends a token the API takes once", async () => {
    accepted = "at_old";
    expect((await createMemberApi(session).get("listings")).status).toBe(200);
    expect(seen).toHaveLength(1);
    expect(refreshSessionTokens).not.toHaveBeenCalled();
  });

  // 2026-12-22: 로그인 주소가 바뀌어 만료 전 토큰이 모두 401 이었고, 로그인한 회원의 매물 목록이 비었다.
  it("sends a rejected call, body and all, once more with a new token", async () => {
    accepted = "at_new";
    const answer = await createMemberApi(session).post("listings", {
      json: { a: 1 },
      throwHttpErrors: false,
    });
    expect(answer.status).toBe(200);
    expect(seen).toEqual(['Bearer at_old {"a":1}', 'Bearer at_new {"a":1}']);
    expect(refreshSessionTokens).toHaveBeenCalledWith("sid_1", "jti_old");
    expect(deleteSession).not.toHaveBeenCalled();
  });

  it("ends the session when the new token is rejected too", async () => {
    accepted = "none";
    const answer = await createMemberApi(session).get("listings", { throwHttpErrors: false });
    expect(answer.status).toBe(401);
    expect(seen).toHaveLength(2);
    expect(deleteSession).toHaveBeenCalledWith("sid_1");
  });

  it("answers the 401 as it is when the session could not be refreshed", async () => {
    accepted = "at_new";
    refreshSessionTokens.mockResolvedValue(null);
    const answer = await createMemberApi(session).get("listings", { throwHttpErrors: false });
    expect(answer.status).toBe(401);
    expect(seen).toHaveLength(1);
  });
});
