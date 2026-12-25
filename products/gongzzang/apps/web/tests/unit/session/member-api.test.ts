// @vitest-environment node

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { heldBy, signedInAs, web } from "../../web-session";

vi.mock("@perfectory/web-session", async (original) =>
  (await import("../../web-session")).mocked(original),
);

const { createMemberApi } = await import("@/lib/session/member-api");

const member = { cookie: "cookie_1", session: heldBy("user_1") };

describe("member API", () => {
  /** The API that takes `accepted` alone; each call it saw, as its token and body. */
  const seen: string[] = [];
  let accepted = "";

  beforeEach(() => {
    vi.resetAllMocks();
    signedInAs(member.session);
    seen.length = 0;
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
    accepted = "first";
    expect((await createMemberApi(member).get("listings")).status).toBe(200);
    expect(seen).toHaveLength(1);
    expect(web.open).not.toHaveBeenCalled();
  });

  // 2026-12-22: 로그인 주소가 바뀌어 만료 전 토큰이 모두 401 이었고, 로그인한 회원의 매물 목록이 비었다.
  it("sends a rejected call, body and all, once more with a new token", async () => {
    accepted = "second";
    const answer = await createMemberApi(member).post("listings", {
      json: { a: 1 },
      throwHttpErrors: false,
    });
    expect(answer.status).toBe(200);
    expect(seen).toEqual(['Bearer first {"a":1}', 'Bearer second {"a":1}']);
    expect(web.open).toHaveBeenCalledWith("cookie_1", "first");
    expect(web.end).not.toHaveBeenCalled();
  });

  it("ends the session when the new token is rejected too", async () => {
    accepted = "none";
    const answer = await createMemberApi(member).get("listings", { throwHttpErrors: false });
    expect(answer.status).toBe(401);
    expect(seen).toHaveLength(2);
    expect(web.end).toHaveBeenCalledWith("cookie_1");
  });

  it("answers the 401 as it is when the session is over", async () => {
    accepted = "second";
    signedInAs(null);
    const answer = await createMemberApi(member).get("listings", { throwHttpErrors: false });
    expect(answer.status).toBe(401);
    expect(seen).toHaveLength(1);
  });
});
