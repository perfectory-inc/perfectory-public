// @vitest-environment node

import { beforeEach, describe, expect, it, vi } from "vitest";

const ISSUER = vi.hoisted(() => "https://issuer.example.com");
const store = vi.hoisted(() => ({
  getSession: vi.fn(),
  deleteSession: vi.fn(),
  replaceSessionIfCurrent: vi.fn(),
  denyToken: vi.fn(),
  REFRESH_TTL_SEC: 2_592_000,
}));
const refreshTokens = vi.hoisted(() => vi.fn());
const revokeRefreshToken = vi.hoisted(() => vi.fn());
const emitAuthEvent = vi.hoisted(() => vi.fn());

vi.mock("@/lib/session/store", () => store);
vi.mock("@/lib/oidc", () => ({ refreshTokens, revokeRefreshToken }));
vi.mock("@/lib/auth/internal-event", () => ({ emitAuthEvent }));
vi.mock("@/lib/session/single-flight", () => ({
  withLock: async (_key: string, _ttl: number, run: () => Promise<unknown>) => run(),
}));
vi.mock("@/lib/env", () => ({
  env: { ZITADEL_ISSUER: ISSUER, ZITADEL_CLIENT_ID: "client" },
}));

const { freshSession } = await import("@/lib/session/refresh");

const now = () => Math.floor(Date.now() / 1000);
const session = (exp: number, issuer?: string) => ({
  sub: "user_1",
  jti: "jti_old",
  roles: ["Operator"],
  access_token: "at_old",
  refresh_token: "rt_old",
  id_token: "it_old",
  exp,
  issuer,
});

describe("fresh session", () => {
  beforeEach(() => {
    for (const fn of [store.getSession, store.deleteSession, store.replaceSessionIfCurrent]) {
      fn.mockReset();
    }
    store.replaceSessionIfCurrent.mockResolvedValue(true);
    refreshTokens.mockReset();
    revokeRefreshToken.mockReset();
    revokeRefreshToken.mockResolvedValue(undefined);
    store.denyToken.mockReset();
    emitAuthEvent.mockReset();
  });

  it("uses a live access token as it is, without asking the issuer", async () => {
    const live = session(now() + 300, ISSUER);
    expect(await freshSession("sid_1", live)).toBe(live);
    expect(refreshTokens).not.toHaveBeenCalled();
  });

  it("refreshes an expired access token before it is forwarded, and denies the old jti", async () => {
    store.getSession.mockResolvedValue(session(now() - 5));
    refreshTokens.mockResolvedValue({
      sub: "user_1",
      jti: "jti_new",
      roles: ["Operator"],
      access_token: "at_new",
      refresh_token: "rt_new",
      id_token: "it_new",
      expires_in: 300,
    });

    const fresh = await freshSession("sid_1", session(now() - 5));

    expect(refreshTokens).toHaveBeenCalledWith(
      expect.objectContaining({ refresh_token: "rt_old" }),
    );
    expect(fresh?.access_token).toBe("at_new");
    expect(store.replaceSessionIfCurrent).toHaveBeenCalledWith(
      "sid_1",
      "jti_old",
      expect.objectContaining({ access_token: "at_new", jti: "jti_new" }),
      store.REFRESH_TTL_SEC,
    );
    expect(store.denyToken).toHaveBeenCalledWith("jti_old", 1);
    expect(revokeRefreshToken).not.toHaveBeenCalled();
  });

  // 2026-12-22: 로그인 주소가 바뀐 뒤 옛 주소가 낸 토큰이 만료까지 401 이라 매물 목록이 비었다.
  it.each([undefined, "https://old-issuer.example.com"])(
    "refreshes a live token issued by %s, which the API no longer accepts",
    async (issuer) => {
      const old = session(now() + 40_000, issuer);
      store.getSession.mockResolvedValue(old);
      refreshTokens.mockResolvedValue({
        sub: "user_1",
        jti: "jti_new",
        roles: [],
        access_token: "at_new",
        refresh_token: "rt_new",
        id_token: "it_new",
        expires_in: 300,
      });

      expect(await freshSession("sid_1", old)).toMatchObject({
        access_token: "at_new",
        issuer: ISSUER,
      });
    },
  );

  // 보안 감사 run-1 NV-19 (W125): 발급자를 기다리는 동안 로그아웃이 세션을 가져갔다.
  it("ends what it minted when logout took the session meanwhile", async () => {
    store.getSession.mockResolvedValueOnce(session(now() - 5)).mockResolvedValueOnce(null);
    store.replaceSessionIfCurrent.mockResolvedValue(false);
    refreshTokens.mockResolvedValue({
      sub: "user_1",
      jti: "jti_new",
      roles: ["Operator"],
      access_token: "at_new",
      refresh_token: "rt_new",
      id_token: "it_new",
      expires_in: 300,
    });

    expect(await freshSession("sid_1", session(now() - 5))).toBeNull();
    expect(store.denyToken).toHaveBeenCalledWith("jti_new", 300);
    expect(revokeRefreshToken).toHaveBeenCalledWith(
      expect.objectContaining({ refresh_token: "rt_new" }),
    );
    expect(emitAuthEvent).not.toHaveBeenCalledWith("RefreshSucceeded", expect.anything());
  });

  it("refreshes a token that ends within the skew", async () => {
    store.getSession.mockResolvedValue(session(now() + 10));
    refreshTokens.mockRejectedValue(new Error("invalid_grant"));

    expect(await freshSession("sid_1", session(now() + 10))).toBeNull();
    expect(refreshTokens).toHaveBeenCalledOnce();
  });

  it("ends the session when the refresh token no longer works", async () => {
    store.getSession.mockResolvedValue(session(now() - 5));
    refreshTokens.mockRejectedValue(new Error("invalid_grant"));

    expect(await freshSession("sid_1", session(now() - 5))).toBeNull();
    expect(store.deleteSession).toHaveBeenCalledWith("sid_1");
    expect(emitAuthEvent).toHaveBeenCalledWith("RefreshFailed", expect.anything());
  });

  it("does not refresh twice when another request already refreshed while this one waited", async () => {
    const refreshed = session(now() + 300, ISSUER);
    store.getSession.mockResolvedValue(refreshed);

    expect(await freshSession("sid_1", session(now() - 5))).toBe(refreshed);
    expect(refreshTokens).not.toHaveBeenCalled();
  });
});
