// @vitest-environment node

import { NextRequest } from "next/server";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const { getSessionMock, takeMemberSessionsMock, denyTokenMock, revokeMock, discoverMock } =
  vi.hoisted(() => ({
    getSessionMock: vi.fn(),
    takeMemberSessionsMock: vi.fn(),
    denyTokenMock: vi.fn(),
    revokeMock: vi.fn(),
    discoverMock: vi.fn(),
  }));

vi.mock("@/lib/session/store", () => ({
  getSession: getSessionMock,
  takeMemberSessions: takeMemberSessionsMock,
  denyToken: denyTokenMock,
}));

vi.mock("next/headers", () => ({ cookies: async () => ({ get: () => undefined }) }));

vi.mock("@/lib/auth/internal-event", () => ({
  emitAuthEvent: vi.fn(async () => undefined),
}));

vi.mock("@/lib/oidc", async () => {
  const actual = await vi.importActual<typeof import("@/lib/oidc")>("@/lib/oidc");
  return { ...actual, discoverAs: discoverMock, revokeRefreshToken: revokeMock };
});

const { POST } = await import("@/app/api/auth/withdraw/route");
const { SID_COOKIE_NAME } = await import("@/lib/session/cookie");

const ISSUER = "https://auth.example.test";

const session = (n: number) => ({
  sub: "user_1",
  jti: `jti_${n}`,
  roles: [],
  access_token: `access-token-${n}`,
  refresh_token: `refresh-token-${n}`,
  id_token: `id-token-${n}`,
  exp: Math.floor(Date.now() / 1000) + 300,
});

function signedInRequest() {
  return new NextRequest("http://localhost:3000/api/auth/withdraw", {
    method: "POST",
    headers: { cookie: `${SID_COOKIE_NAME}=sid_1` },
  });
}

describe("withdraw route", () => {
  const fetchMock = vi.fn();

  beforeEach(() => {
    vi.clearAllMocks();
    vi.stubGlobal("fetch", fetchMock);
    vi.spyOn(console, "error").mockImplementation(() => undefined);
    getSessionMock.mockResolvedValue(session(1));
    takeMemberSessionsMock.mockResolvedValue([session(1), session(2)]);
    discoverMock.mockResolvedValue({
      issuer: ISSUER,
      end_session_endpoint: `${ISSUER}/discovered/end-session`,
    });
    revokeMock.mockResolvedValue(undefined);
  });

  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it("after the member API's 202, ends every session of the person and signs out", async () => {
    fetchMock.mockResolvedValue(new Response(null, { status: 202 }));

    const response = await POST(signedInRequest());

    const [request] = fetchMock.mock.calls[0] as [Request];
    expect(request.url).toMatch(/[^/]\/v1\/members\/me$/);
    expect(request.method).toBe("DELETE");
    expect(request.headers.get("authorization")).toBe("Bearer access-token-1");
    expect(takeMemberSessionsMock).toHaveBeenCalledWith("user_1");
    expect(denyTokenMock.mock.calls.map(([jti]) => jti)).toEqual(["jti_1", "jti_2"]);
    expect(revokeMock).toHaveBeenCalledTimes(2);
    expect(response.status).toBe(302);
    const location = new URL(String(response.headers.get("location")));
    expect(location.origin + location.pathname).toBe(`${ISSUER}/discovered/end-session`);
    expect(response.headers.get("set-cookie")).toContain(SID_COOKIE_NAME);
  });

  it.each([
    [500, 502],
    [404, 502],
    [401, 401],
  ])("deletes nothing when the member API answers %i", async (upstream, expected) => {
    fetchMock.mockResolvedValue(new Response(null, { status: upstream }));

    const response = await POST(signedInRequest());

    expect(response.status).toBe(expected);
    expect(takeMemberSessionsMock).not.toHaveBeenCalled();
    expect(denyTokenMock).not.toHaveBeenCalled();
    expect(response.headers.get("set-cookie")).toBeNull();
  });

  it("deletes nothing when the member API cannot be reached", async () => {
    fetchMock.mockRejectedValue(new Error("down"));

    const response = await POST(signedInRequest());

    expect(response.status).toBe(502);
    expect(takeMemberSessionsMock).not.toHaveBeenCalled();
  });

  it("asks for sign-in without a session", async () => {
    getSessionMock.mockResolvedValue(null);

    const response = await POST(signedInRequest());

    expect(response.status).toBe(401);
    expect(fetchMock).not.toHaveBeenCalled();
  });
});
