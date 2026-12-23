// @vitest-environment node

import { beforeEach, describe, expect, it, vi } from "vitest";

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
class Refused extends Error {}
vi.mock("@/lib/oidc", () => ({
  refreshTokens,
  revokeRefreshToken,
  refreshRefused: (error: unknown) => error instanceof Refused,
}));
vi.mock("@/lib/auth/internal-event", () => ({ emitAuthEvent }));
vi.mock("@/lib/session/single-flight", () => ({
  withLock: async (_key: string, _ttl: number, run: () => Promise<unknown>) => run(),
}));
vi.mock("@/lib/env", () => ({
  env: { ZITADEL_ISSUER: "https://issuer.example.com", ZITADEL_CLIENT_ID: "client" },
}));

const { freshSession, refreshSessionTokens, RefreshUnavailableError } = await import(
  "@/lib/session/refresh"
);

const now = () => Math.floor(Date.now() / 1000);
const session = (exp: number) => ({
  sub: "user_1",
  jti: "jti_old",
  roles: ["Operator"],
  access_token: "at_old",
  refresh_token: "rt_old",
  id_token: "it_old",
  exp,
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
    const live = session(now() + 300);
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

  it("refreshes a live token the API rejected, and leaves one another request already replaced", async () => {
    store.getSession.mockResolvedValue(session(now() + 40_000));
    refreshTokens.mockRejectedValue(new Refused());

    expect(await refreshSessionTokens("sid_1", "jti_older")).toMatchObject({ jti: "jti_old" });
    expect(refreshTokens).not.toHaveBeenCalled();
    expect(await refreshSessionTokens("sid_1", "jti_old")).toBeNull();
    expect(refreshTokens).toHaveBeenCalledOnce();
  });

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
    refreshTokens.mockRejectedValue(new Refused());

    expect(await freshSession("sid_1", session(now() + 10))).toBeNull();
    expect(refreshTokens).toHaveBeenCalledOnce();
  });

  it("ends the session when the refresh token no longer works", async () => {
    store.getSession.mockResolvedValue(session(now() - 5));
    refreshTokens.mockRejectedValue(new Refused());

    expect(await freshSession("sid_1", session(now() - 5))).toBeNull();
    expect(store.deleteSession).toHaveBeenCalledWith("sid_1");
    expect(emitAuthEvent).toHaveBeenCalledWith("RefreshFailed", expect.anything());
  });

  it("keeps the session when the issuer cannot answer", async () => {
    refreshTokens.mockRejectedValue(new TypeError("fetch failed"));

    store.getSession.mockResolvedValue(session(now() - 5));
    await expect(freshSession("sid_1", session(now() - 5))).rejects.toThrow(
      RefreshUnavailableError,
    );
    const lastSeconds = session(now() + 10);
    store.getSession.mockResolvedValue(lastSeconds);
    expect(await freshSession("sid_1", lastSeconds)).toBe(lastSeconds);
    expect(store.deleteSession).not.toHaveBeenCalled();
  });

  it("uses the session of the request that spent the same refresh token first", async () => {
    const theirs = { ...session(now() + 300), jti: "jti_theirs" };
    store.getSession.mockResolvedValueOnce(session(now() - 5)).mockResolvedValueOnce(theirs);
    refreshTokens.mockRejectedValue(new Refused());

    expect(await freshSession("sid_1", session(now() - 5))).toBe(theirs);
    expect(store.deleteSession).not.toHaveBeenCalled();
  });

  it("does not refresh twice when another request already refreshed while this one waited", async () => {
    const refreshed = session(now() + 300);
    store.getSession.mockResolvedValue(refreshed);

    expect(await freshSession("sid_1", session(now() - 5))).toBe(refreshed);
    expect(refreshTokens).not.toHaveBeenCalled();
  });
});
