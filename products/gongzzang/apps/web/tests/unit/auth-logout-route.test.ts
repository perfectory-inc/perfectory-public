// @vitest-environment node

import { NextRequest } from "next/server";
import { beforeEach, describe, expect, it, vi } from "vitest";

const { getSessionMock, deleteSessionMock, redisSetMock, revokeMock, discoverMock } = vi.hoisted(
  () => ({
    getSessionMock: vi.fn(),
    deleteSessionMock: vi.fn(),
    redisSetMock: vi.fn(),
    revokeMock: vi.fn(),
    discoverMock: vi.fn(),
  }),
);

vi.mock("@/lib/session/store", () => ({
  getSession: getSessionMock,
  deleteSession: deleteSessionMock,
}));

vi.mock("@/lib/session/redis", () => ({
  getRedis: () => ({ set: redisSetMock }),
}));

vi.mock("@/lib/auth/internal-event", () => ({
  emitAuthEvent: vi.fn(async () => undefined),
}));

vi.mock("@/lib/oidc", async () => {
  const actual = await vi.importActual<typeof import("@/lib/oidc")>("@/lib/oidc");
  return { ...actual, discoverAs: discoverMock, revokeRefreshToken: revokeMock };
});

const { POST } = await import("@/app/api/auth/logout/route");
const { SID_COOKIE_NAME } = await import("@/lib/session/cookie");

const ISSUER = "https://auth.example.test";

function signedInRequest() {
  return new NextRequest("http://localhost:3000/api/auth/logout", {
    method: "POST",
    headers: { cookie: `${SID_COOKIE_NAME}=sid_1` },
  });
}

describe("logout route", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    getSessionMock.mockResolvedValue({
      sub: "user_1",
      jti: "jti_1",
      roles: [],
      access_token: "access-token-1",
      refresh_token: "refresh-token-1",
      id_token: "id-token-1",
      exp: Math.floor(Date.now() / 1000) + 300,
    });
    discoverMock.mockResolvedValue({
      issuer: ISSUER,
      end_session_endpoint: `${ISSUER}/discovered/end-session`,
    });
    revokeMock.mockResolvedValue(undefined);
  });

  it("revokes the refresh token at the issuer (RFC 7009) and redirects to the discovered end_session_endpoint", async () => {
    const response = await POST(signedInRequest());

    expect(revokeMock).toHaveBeenCalledWith(
      expect.objectContaining({ refresh_token: "refresh-token-1" }),
    );
    expect(deleteSessionMock).toHaveBeenCalledWith("sid_1");
    expect(response.status).toBe(302);
    const location = new URL(String(response.headers.get("location")));
    expect(location.origin + location.pathname).toBe(`${ISSUER}/discovered/end-session`);
    expect(location.searchParams.get("id_token_hint")).toBe("id-token-1");
  });

  it("still signs out locally when the revocation fails", async () => {
    revokeMock.mockRejectedValue(new Error("issuer down"));
    vi.spyOn(console, "error").mockImplementation(() => undefined);

    const response = await POST(signedInRequest());

    expect(deleteSessionMock).toHaveBeenCalledWith("sid_1");
    expect(redisSetMock).toHaveBeenCalledWith("jti:deny:jti_1", "1", "EX", expect.any(Number));
    expect(response.status).toBe(302);
    expect(response.headers.get("set-cookie")).toContain(SID_COOKIE_NAME);
  });

  it("redirects home when discovery fails after the local sign-out", async () => {
    discoverMock.mockRejectedValue(new Error("issuer down"));
    vi.spyOn(console, "error").mockImplementation(() => undefined);

    const response = await POST(signedInRequest());

    expect(deleteSessionMock).toHaveBeenCalledWith("sid_1");
    expect(response.headers.get("location")).toBe("/");
  });
});
