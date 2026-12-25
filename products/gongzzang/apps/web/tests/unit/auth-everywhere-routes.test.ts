// @vitest-environment node

import { NextRequest } from "next/server";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const { getSessionMock, takeMemberSessionsMock, revokeMock, discoverMock } = vi.hoisted(() => ({
  getSessionMock: vi.fn(),
  takeMemberSessionsMock: vi.fn(),
  revokeMock: vi.fn(),
  discoverMock: vi.fn(),
}));

vi.mock("@/lib/session/store", () => ({
  getSession: getSessionMock,
  takeMemberSessions: takeMemberSessionsMock,
}));

vi.mock("@/lib/session/refresh", () => ({
  freshSession: vi.fn(),
  refreshSessionTokens: async () => null,
}));

vi.mock("next/headers", () => ({ cookies: async () => ({ get: () => undefined }) }));

vi.mock("@/lib/oidc", async () => {
  const actual = await vi.importActual<typeof import("@/lib/oidc")>("@/lib/oidc");
  return { ...actual, discoverAs: discoverMock, revokeRefreshToken: revokeMock };
});

const { POST } = await import("@/app/api/auth/withdraw/route");
const { POST: signOut } = await import("@/app/api/auth/logout/everywhere/route");
const { POST: start } = await import("@/app/api/auth/sign-in/identity/route");
const { POST: set } = await import("@/app/api/auth/sign-in/password/new/route");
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

const sending = (body: unknown, cookie?: string) =>
  new NextRequest("http://localhost:3000/", {
    method: "POST",
    body: JSON.stringify(body),
    ...(cookie && { headers: { cookie } }),
  });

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
    fetchMock
      .mockResolvedValueOnce(new Response(null, { status: 202 }))
      .mockResolvedValueOnce(new Response(null, { status: 204 }));

    const response = await POST(signedInRequest());

    const [address, call] = fetchMock.mock.calls[0] as [string, RequestInit];
    expect(address).toMatch(/[^/]\/v1\/me$/);
    expect(call.method).toBe("DELETE");
    expect(new Headers(call.headers).get("authorization")).toBe("Bearer access-token-1");
    expect(takeMemberSessionsMock).toHaveBeenCalledWith("user_1");
    expect(revokeMock.mock.calls.map(([sent]) => sent.refresh_token)).toEqual([
      "refresh-token-1",
      "refresh-token-2",
    ]);
    expect(response.status).toBe(200);
    const location = new URL((await response.json()).url);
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
    expect(revokeMock).not.toHaveBeenCalled();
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

    for (const route of [POST, signOut]) {
      expect((await route(signedInRequest())).status).toBe(401);
    }
    expect(fetchMock).not.toHaveBeenCalled();
    expect(takeMemberSessionsMock).not.toHaveBeenCalled();
  });

  it("signs a member out of every device and leaves the member as they are", async () => {
    fetchMock.mockResolvedValue(new Response(null, { status: 204 }));

    const response = await signOut(signedInRequest());

    // One call alone, which keeps the record of it.
    expect(fetchMock).toHaveBeenCalledExactlyOnceWith(
      expect.stringMatching(/[^/]\/v1\/sign-out$/),
      expect.objectContaining({ body: '{"sub":"user_1"}' }),
    );
    expect(revokeMock.mock.calls.map(([sent]) => sent.refresh_token)).toEqual([
      "refresh-token-1",
      "refresh-token-2",
    ]);
    expect(response.headers.get("set-cookie")).toContain(SID_COOKIE_NAME);
  });

  it.each([
    [200, { sub: "user_1" }, 204, 2],
    [422, { code: "password_weak" }, 422, 0],
  ])(
    "ends every session once the password is another (%i)",
    async (status, body, wanted, ended) => {
      const passed: Record<string, unknown>[] = [];
      const answers = (answer: unknown, status: number) =>
        fetchMock.mockImplementationOnce(async (_address: string, init: { body: string }) => {
          passed.push(JSON.parse(init.body));
          return Response.json(answer, { status });
        });
      answers({ auth_url: "https://window.test/", handle: "sealed" }, 201);
      const started = await start(sending({ return_url: "http://localhost:3000/identity-return" }));
      expect(started.status).toBe(201);
      const cookie = started.headers.get("set-cookie") ?? "";
      expect(cookie).toContain("HttpOnly");
      const browser = String(passed[0]?.browser);
      expect(browser.length).toBeGreaterThanOrEqual(32);

      answers(body, status);
      const chosen = { proof: "a-proof", email: "me@example.com", password: "synthetic" };
      const response = await set(sending(chosen, cookie.split(";")[0]));

      expect(passed[1]).toEqual({ ...chosen, browser });
      expect(response.status).toBe(wanted);
      expect(revokeMock).toHaveBeenCalledTimes(ended);
      // Whose it was stays on the server, and the browser's value goes once it is used.
      expect(await response.text()).not.toContain("user_1");
      expect((response.headers.get("set-cookie") ?? "").includes("Max-Age=0")).toBe(status === 200);
    },
  );

  it("sets nothing for a browser that verified no one", async () => {
    const response = await set(sending({ proof: "a-proof", email: "", password: "" }));

    expect(response.status).toBe(422);
    expect(await response.json()).toEqual({ code: "identity_refused" });
    expect(fetchMock).not.toHaveBeenCalled();
  });
});
