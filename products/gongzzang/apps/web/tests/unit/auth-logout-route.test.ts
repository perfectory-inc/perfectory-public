// @vitest-environment node

import { NextRequest } from "next/server";
import { beforeEach, describe, expect, it, vi } from "vitest";

const { takeSessionMock, denyTokenMock, revokeMock, discoverMock } = vi.hoisted(() => ({
  takeSessionMock: vi.fn(),
  denyTokenMock: vi.fn(),
  revokeMock: vi.fn(),
  discoverMock: vi.fn(),
}));

vi.mock("@/lib/session/store", () => ({
  takeSession: takeSessionMock,
  denyToken: denyTokenMock,
}));

vi.mock("next/headers", () => ({ cookies: async () => ({ get: () => undefined }) }));

vi.mock("@/lib/oidc", async () => {
  const actual = await vi.importActual<typeof import("@/lib/oidc")>("@/lib/oidc");
  return { ...actual, discoverAs: discoverMock, revokeRefreshToken: revokeMock };
});

const { POST } = await import("@/app/api/auth/logout/route");
const { SID_COOKIE_NAME } = await import("@/lib/session/cookie");

const ISSUER = "https://auth.example.test";

function signedInRequest(returnTo?: string) {
  const body = new FormData();
  if (returnTo) body.set("returnTo", returnTo);
  return new NextRequest("http://localhost:3000/api/auth/logout", {
    method: "POST",
    body,
    headers: { cookie: `${SID_COOKIE_NAME}=sid_1` },
  });
}

describe("logout route", () => {
  const fetchMock = vi.fn();

  beforeEach(() => {
    vi.clearAllMocks();
    vi.stubGlobal("fetch", fetchMock);
    fetchMock.mockResolvedValue(new Response(null, { status: 204 }));
    takeSessionMock.mockResolvedValue({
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
    expect(takeSessionMock).toHaveBeenCalledWith("sid_1");
    expect(response.status).toBe(302);
    const location = new URL(String(response.headers.get("location")));
    expect(location.origin + location.pathname).toBe(`${ISSUER}/discovered/end-session`);
    expect(location.searchParams.get("id_token_hint")).toBe("id-token-1");
  });

  it("sends one who logs in again as another account back to where they were, on this site only", async () => {
    const response = await POST(signedInRequest("/listings?p=listing.l1"));
    expect(denyTokenMock).toHaveBeenCalledWith("jti_1", expect.any(Number));
    expect(response.headers.get("location")).toBe("/login?returnTo=%2Flistings%3Fp%3Dlisting.l1");
    expect(response.headers.get("set-cookie")).toContain(SID_COOKIE_NAME);
    const away = await POST(signedInRequest("//evil.example"));
    expect(away.headers.get("location")).toBe("/login?returnTo=%2Fme");
  });

  it("tells the member service who signed out, and signs out though it does not answer", async () => {
    const warned = vi.spyOn(console, "warn").mockImplementation(() => undefined);
    for (const answer of [
      () => Promise.resolve(new Response(null, { status: 204 })),
      () => Promise.resolve(new Response(null, { status: 503 })),
      () => Promise.reject(new TypeError("fetch failed")),
    ]) {
      fetchMock.mockImplementation(answer);
      const response = await POST(signedInRequest());
      expect(response.headers.get("set-cookie")).toContain(SID_COOKIE_NAME);
      const [address, init] = fetchMock.mock.lastCall as [string, RequestInit];
      expect(address).toMatch(/[^/]\/v1\/sign-out$/);
      expect(init.body).toBe('{"sub":"user_1"}');
    }
    expect(warned).toHaveBeenCalledTimes(2);
  });

  it("still signs out locally when the revocation fails", async () => {
    revokeMock.mockRejectedValue(new Error("issuer down"));
    vi.spyOn(console, "error").mockImplementation(() => undefined);

    const response = await POST(signedInRequest());

    expect(takeSessionMock).toHaveBeenCalledWith("sid_1");
    expect(denyTokenMock).toHaveBeenCalledWith("jti_1", expect.any(Number));
    expect(response.status).toBe(302);
    expect(response.headers.get("set-cookie")).toContain(SID_COOKIE_NAME);
  });

  it("redirects home when discovery fails after the local sign-out", async () => {
    discoverMock.mockRejectedValue(new Error("issuer down"));
    vi.spyOn(console, "error").mockImplementation(() => undefined);

    const response = await POST(signedInRequest());

    expect(takeSessionMock).toHaveBeenCalledWith("sid_1");
    expect(response.headers.get("location")).toBe("/");
  });
});
