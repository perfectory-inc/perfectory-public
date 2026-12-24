// @vitest-environment node

import { NextRequest } from "next/server";
import { beforeEach, describe, expect, it, vi } from "vitest";

const { apiMock, checkRateMock, createMemberApiMock, freshSessionMock, getSessionMock } =
  vi.hoisted(() => ({
    apiMock: vi.fn(),
    createMemberApiMock: vi.fn(),
    checkRateMock: vi.fn(),
    freshSessionMock: vi.fn(async (_sid: string, session: unknown) => session),
    getSessionMock: vi.fn(),
  }));

vi.mock("next-intl/server", () => ({
  getTranslations: vi.fn(async () => (key: string) => key),
}));

vi.mock("@/lib/api", () => ({
  createServerApi: vi.fn(() => apiMock),
}));

vi.mock("@/lib/session/store", () => ({
  getSession: getSessionMock,
}));

// Token refresh has its own test (tests/unit/session/refresh.test.ts); here a session is used as read.
vi.mock("@/lib/session/refresh", () => ({
  freshSession: freshSessionMock,
  RefreshUnavailableError: class extends Error {},
}));

// The member's token, and its one retry, have their own test (tests/unit/session/member-api.test.ts).
vi.mock("@/lib/session/member-api", () => ({
  createMemberApi: createMemberApiMock,
}));

vi.mock("@/lib/ratelimit", () => ({
  checkRate: checkRateMock,
  LOAD_TOKEN_HEADER: "Foundation-Load-Token",
}));

const { GET, POST, PUT } = await import("@/app/api/proxy/[...path]/route");
const { RefreshUnavailableError } = await import("@/lib/session/refresh");

function session(role = "Buyer") {
  return {
    sub: "user_1",
    jti: "jti_1",
    roles: role === "Buyer" ? [] : [role],
    access_token: "access-token-1",
    refresh_token: "refresh-token-1",
    id_token: "id-token-1",
    exp: 4_102_444_800,
  };
}

describe("api proxy route", () => {
  beforeEach(() => {
    apiMock.mockReset();
    createMemberApiMock.mockReset();
    createMemberApiMock.mockReturnValue(apiMock);
    checkRateMock.mockReset();
    checkRateMock.mockResolvedValue({ allowed: true, remaining: 99 });
    getSessionMock.mockReset();
    getSessionMock.mockResolvedValue(null);
  });

  it("rejects unregistered backend proxy paths before upstream call", async () => {
    const response = await GET(
      new NextRequest("http://localhost:3000/api/proxy/internal/raw-listing-export"),
      {
        params: Promise.resolve({
          path: ["internal", "raw-listing-export"],
        }),
      },
    );

    expect(response.status).toBe(404);
    expect(await response.json()).toMatchObject({
      type: "https://gongzzang.com/errors/proxy/route-not-allowed",
      status: 404,
    });
    expect(apiMock).not.toHaveBeenCalled();
  });

  it("matches the policy on the path it forwards, so dot segments cannot reach another route", async () => {
    // A template takes free segments; ".." in them used to match it and then resolve to a
    // different backend path when the HTTP client normalized the URL.
    const response = await POST(
      new NextRequest("http://localhost:3000/api/proxy/listings/%2e%2e/bookmark", {
        method: "POST",
        headers: { cookie: "sid=sid_1" },
      }),
      {
        params: Promise.resolve({
          path: ["listings", "..", "bookmark"],
        }),
      },
    );

    expect(response.status).toBe(404);
    expect(apiMock).not.toHaveBeenCalled();
  });

  it("forwards the query string to the route it matched", async () => {
    getSessionMock.mockResolvedValueOnce(session());
    apiMock.mockResolvedValueOnce(
      new Response('{"items":[]}', {
        status: 200,
        headers: {
          "content-type": "application/json",
          "x-request-id": "req_QUERYFORWARD0000000000000",
        },
      }),
    );

    const response = await GET(
      new NextRequest("http://localhost:3000/api/proxy/me/notifications?cursor=c_1", {
        headers: { cookie: "sid=sid_1" },
      }),
      {
        params: Promise.resolve({
          path: ["me", "notifications"],
        }),
      },
    );

    expect(response.status).toBe(200);
    expect(response.headers.get("x-request-id")).toBe("req_QUERYFORWARD0000000000000");
    expect(await response.json()).toEqual({ items: [] });
    expect(apiMock).toHaveBeenCalledWith(
      "me/notifications",
      expect.objectContaining({
        searchParams: { cursor: "c_1" },
      }),
    );
  });

  it("forwards a write's If-Match and Idempotency-Key", async () => {
    getSessionMock.mockResolvedValueOnce(session());
    apiMock.mockResolvedValueOnce(
      new Response("{}", { status: 200, headers: { "content-type": "application/json" } }),
    );

    const response = await PUT(
      new NextRequest("http://localhost:3000/api/proxy/listings/l_1", {
        method: "PUT",
        headers: {
          cookie: "sid=sid_1",
          "if-match": '"3"',
          "idempotency-key": "one",
          "content-type": "application/json",
        },
        body: "{}",
      }),
      { params: Promise.resolve({ path: ["listings", "l_1"] }) },
    );

    expect(response.status).toBe(200);
    expect(apiMock).toHaveBeenCalledWith(
      "listings/l_1",
      expect.objectContaining({
        method: "PUT",
        headers: expect.objectContaining({ "If-Match": '"3"', "Idempotency-Key": "one" }),
      }),
    );
  });

  it("passes our load test's token on to the API, whose rate limit skips it too", async () => {
    getSessionMock.mockResolvedValueOnce(session());
    apiMock.mockResolvedValueOnce(
      new Response("{}", { status: 200, headers: { "content-type": "application/json" } }),
    );

    await PUT(
      new NextRequest("http://localhost:3000/api/proxy/listings/l_1", {
        method: "PUT",
        headers: {
          cookie: "sid=sid_1",
          "foundation-load-token": "t",
          "content-type": "application/json",
        },
        body: "{}",
      }),
      { params: Promise.resolve({ path: ["listings", "l_1"] }) },
    );

    expect(apiMock).toHaveBeenCalledWith(
      "listings/l_1",
      expect.objectContaining({
        headers: expect.objectContaining({ "Foundation-Load-Token": "t" }),
      }),
    );
  });

  it("sends a paper on as the bytes it is, and waits as long as the API may", async () => {
    getSessionMock.mockResolvedValueOnce(session());
    apiMock.mockResolvedValueOnce(Response.json({}));
    const bytes = new Uint8Array([0x25, 0x50, 0x44, 0x46]);

    await POST(
      new NextRequest("http://localhost:3000/api/proxy/me/documents?kind=title_deed", {
        method: "POST",
        headers: { cookie: "sid=sid_1", "content-type": "application/pdf" },
        body: bytes,
      }),
      { params: Promise.resolve({ path: ["me", "documents"] }) },
    );

    const [path, sent] = apiMock.mock.calls[0] ?? [];
    expect(path).toBe("me/documents");
    expect(new Uint8Array(sent.body)).toEqual(bytes);
    expect(sent.json).toBeUndefined();
    expect(sent.headers["content-type"]).toBe("application/pdf");
    expect(sent.searchParams).toEqual({ kind: "title_deed" });
    expect(sent.timeout).toBeGreaterThan(25_000);
  });

  it("passes a member's map tile on as bytes, for that member's browser alone", async () => {
    getSessionMock.mockResolvedValue(session());
    const bytes = new Uint8Array([0x1a, 0xff, 0x00, 0x80]);
    apiMock.mockResolvedValue(
      new Response(bytes, { headers: { "content-type": "application/vnd.mapbox-vector-tile" } }),
    );
    const response = await GET(
      new NextRequest("http://localhost:3000/api/proxy/listings/tiles/14/1/2?filter=x", {
        headers: { cookie: "sid=sid_1" },
      }),
      { params: Promise.resolve({ path: ["listings", "tiles", "14", "1", "2"] }) },
    );
    expect(response.status).toBe(200);
    expect(new Uint8Array(await response.arrayBuffer())).toEqual(bytes);
    expect(response.headers.get("cache-control")).toBe("private, no-store");
    expect(apiMock).toHaveBeenCalledWith(
      "listings/tiles/14/1/2",
      expect.objectContaining({ searchParams: { filter: "x" } }),
    );
  });

  it("preserves binary responses as bytes", async () => {
    getSessionMock.mockResolvedValueOnce(session());
    const bytes = new Uint8Array([0xff, 0xd8, 0xff, 0xdb]);
    apiMock.mockResolvedValueOnce(
      new Response(bytes, {
        status: 200,
        headers: {
          "content-type": "image/jpeg",
          "x-request-id": "req_BINARYIMAGE0000000000000",
        },
      }),
    );

    const response = await GET(
      new NextRequest("http://localhost:3000/api/proxy/me/bookmarks", {
        headers: { cookie: "sid=sid_1" },
      }),
      {
        params: Promise.resolve({
          path: ["me", "bookmarks"],
        }),
      },
    );

    expect(response.status).toBe(200);
    expect(response.headers.get("content-type")).toBe("image/jpeg");
    expect(new Uint8Array(await response.arrayBuffer())).toEqual(bytes);
    expect(createMemberApiMock).toHaveBeenCalledWith(session());
    expect(apiMock).toHaveBeenCalledWith("me/bookmarks", expect.anything());
  });

  it("passes a saved write's empty answer on, not as an unreachable API", async () => {
    getSessionMock.mockResolvedValueOnce(session());
    apiMock.mockResolvedValueOnce(new Response(null, { status: 204 }));

    const response = await POST(
      new NextRequest("http://localhost:3000/api/proxy/me/consents", {
        method: "POST",
        headers: { cookie: "sid=sid_1", "content-type": "application/json" },
        body: JSON.stringify({ answers: [] }),
      }),
      { params: Promise.resolve({ path: ["me", "consents"] }) },
    );

    expect(response.status).toBe(204);
    expect(await response.text()).toBe("");
  });

  it("does not sign a member out while the token cannot be refreshed", async () => {
    getSessionMock.mockResolvedValue(session());
    freshSessionMock.mockRejectedValueOnce(new RefreshUnavailableError());

    const response = await GET(
      new NextRequest("http://localhost:3000/api/proxy/me/bookmarks", {
        headers: { cookie: "sid=sid_1" },
      }),
      { params: Promise.resolve({ path: ["me", "bookmarks"] }) },
    );

    expect(response.status).toBe(502);
    expect(apiMock).not.toHaveBeenCalled();
  });

  it("rejects authenticated proxy paths without a valid session", async () => {
    const response = await GET(new NextRequest("http://localhost:3000/api/proxy/me/bookmarks"), {
      params: Promise.resolve({
        path: ["me", "bookmarks"],
      }),
    });

    expect(response.status).toBe(401);
    expect(await response.json()).toMatchObject({
      type: "https://gongzzang.com/errors/proxy/session-required",
      status: 401,
    });
    expect(apiMock).not.toHaveBeenCalled();
  });

  it("rate limits authenticated proxy paths from the generated route policy", async () => {
    getSessionMock.mockResolvedValueOnce(session());
    checkRateMock.mockResolvedValueOnce({ allowed: false, remaining: 0 });

    const response = await GET(
      new NextRequest("http://localhost:3000/api/proxy/me/notifications", {
        headers: {
          cookie: "sid=sid_1",
          "x-forwarded-for": "2.2.2.2",
        },
      }),
      {
        params: Promise.resolve({
          path: ["me", "notifications"],
        }),
      },
    );

    expect(response.status).toBe(429);
    expect(await response.json()).toMatchObject({
      type: "https://gongzzang.com/errors/proxy/too-many-requests",
      status: 429,
    });
    expect(checkRateMock).toHaveBeenCalledWith(
      "api-proxy:authenticated-read:user_1",
      1200,
      60,
      expect.any(Headers),
    );
    expect(apiMock).not.toHaveBeenCalled();
  });

  it("passes a listing write of a member with no role on — the API answers whether they hold an office", async () => {
    getSessionMock.mockResolvedValueOnce(session("Buyer"));
    apiMock.mockResolvedValueOnce(
      new Response(JSON.stringify({ listing_id: "01900000-0000-7000-8000-000000000001" }), {
        status: 201,
        headers: { "content-type": "application/json" },
      }),
    );

    const response = await POST(
      new NextRequest("http://localhost:3000/api/proxy/listings", {
        method: "POST",
        headers: { cookie: "sid=sid_1" },
        body: JSON.stringify({ title: "listing" }),
      }),
      {
        params: Promise.resolve({
          path: ["listings"],
        }),
      },
    );

    expect(response.status).toBe(201);
    expect(createMemberApiMock).toHaveBeenCalledWith(session());
    expect(apiMock).toHaveBeenCalledWith("listings", expect.anything());
  });
});
