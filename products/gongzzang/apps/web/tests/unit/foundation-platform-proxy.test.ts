// @vitest-environment node

import { NextRequest } from "next/server";
import { beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@/lib/ratelimit", () => ({
  checkRate: vi.fn(),
}));

vi.mock("@/lib/session/store", () => ({
  getSession: vi.fn(),
}));

vi.mock("@/lib/map/vector-tile-manifest", () => ({
  resolveVectorTileAllowedOrigins: () => ["https://foundation-platform.example.com"],
}));

const { proxy } = await import("@/proxy");
const { checkRate } = await import("@/lib/ratelimit");
const checkRateMock = vi.mocked(checkRate);

describe("proxy public map access", () => {
  beforeEach(() => {
    checkRateMock.mockReset();
    checkRateMock.mockResolvedValue({ allowed: true, remaining: 99 });
  });

  it("sends an API proxy request without sid to login, with no public map rate check", async () => {
    // The registry's public routes are pages; every /api/proxy path needs a session.
    const req = new NextRequest(
      "http://localhost:3000/api/proxy/listings/01900000-0000-7000-8000-000000000001",
    );

    const res = await proxy(req);

    expect(res.status).toBe(307);
    expect(new URL(res.headers.get("location") ?? "").pathname).toBe("/login");
    expect(checkRateMock).not.toHaveBeenCalled();
  });

  it("opens the browsing pages without sid, each counted against its public rate", async () => {
    for (const path of [
      "/listings",
      "/listings/01900000-0000-7000-8000-000000000001",
      "/complexes",
    ]) {
      checkRateMock.mockClear();
      const res = await proxy(new NextRequest(`http://localhost:3000${path}`));

      expect(res.status, path).toBe(200);
      expect(checkRateMock, path).toHaveBeenCalledOnce();
    }
  });

  it("opens the files search engines and link previews read, without sid", async () => {
    for (const path of ["/robots.txt", "/sitemap.xml", "/opengraph-image.png"]) {
      const res = await proxy(new NextRequest(`http://localhost:3000${path}`));

      expect(res.status, path).toBe(200);
    }
  });

  it("refuses a browsing page past its public rate", async () => {
    checkRateMock.mockResolvedValue({ allowed: false, remaining: 0 });

    const res = await proxy(new NextRequest("http://localhost:3000/listings"));

    expect(res.status).toBe(429);
  });

  it("still sends the member pages without sid to login", async () => {
    for (const path of ["/me/listings", "/profile", "/complexes/x"]) {
      const res = await proxy(new NextRequest(`http://localhost:3000${path}`));

      expect(res.status, path).toBe(307);
      expect(new URL(res.headers.get("location") ?? "").pathname, path).toBe("/login");
    }
  });

  it("does not expose dev-x9-test in production", async () => {
    vi.stubEnv("NODE_ENV", "production");
    try {
      const req = new NextRequest("https://gongzzang.com/dev-x9-test");

      const res = await proxy(req);

      expect(res.status).toBe(404);
    } finally {
      vi.unstubAllEnvs();
    }
  });

  it("allows foundation-platform vector tile manifest origin in production CSP", async () => {
    vi.stubEnv("NODE_ENV", "production");
    try {
      const req = new NextRequest("http://localhost:3000/login");

      const res = await proxy(req);

      expect(res.headers.get("content-security-policy")).toContain(
        "https://foundation-platform.example.com",
      );
    } finally {
      vi.unstubAllEnvs();
    }
  });

  it("hands Next the same CSP on the request so it can put the nonce on its own scripts", async () => {
    const res = await proxy(new NextRequest("http://localhost:3000/login"));
    const responseCsp = res.headers.get("content-security-policy") ?? "";

    // NextResponse.next({ request: { headers } }) carries request overrides as x-middleware-request-*.
    expect(res.headers.get("x-middleware-request-content-security-policy")).toBe(responseCsp);
    expect(cspDirective(responseCsp, "script-src")).toMatch(/'nonce-[A-Za-z0-9+/=]+'/);
    expect(cspDirective(responseCsp, "script-src")).not.toContain("'unsafe-inline'");
    expect(res.headers.get("x-middleware-request-x-csp-nonce")).toBeNull();
  });

  it("allows Naver HTTP resources only for local production preview CSP", async () => {
    vi.stubEnv("NODE_ENV", "production");
    try {
      const localReq = new NextRequest("http://localhost:3900/login");
      const localRes = await proxy(localReq);
      const localCsp = localRes.headers.get("content-security-policy") ?? "";

      expect(cspDirective(localCsp, "script-src")).toContain(" http: https:");
      expect(cspDirective(localCsp, "img-src")).toContain(" http: https:");
      expect(cspDirective(localCsp, "connect-src")).toContain(" http: https:");

      const productionReq = new NextRequest("https://gongzzang.com/login");
      const productionRes = await proxy(productionReq);
      const productionCsp = productionRes.headers.get("content-security-policy") ?? "";

      expect(cspDirective(productionCsp, "script-src")).not.toContain(" http:");
      expect(cspDirective(productionCsp, "img-src")).not.toContain(" http:");
      // The gl SDK fetches its style JSON from map.pstatic.net; without this the map stays blank.
      expect(cspDirective(productionCsp, "connect-src")).toContain("https://*.pstatic.net");
      // A listing photo's presigned PUT and its owner's signed GET.
      expect(cspDirective(productionCsp, "connect-src")).toContain(
        "https://*.r2.cloudflarestorage.com",
      );
      expect(cspDirective(productionCsp, "img-src")).toContain(
        "https://*.r2.cloudflarestorage.com",
      );
    } finally {
      vi.unstubAllEnvs();
    }
  });
});

function cspDirective(csp: string, name: string): string {
  return (
    csp
      .split(";")
      .map((part) => part.trim())
      .find((part) => part.startsWith(name)) ?? ""
  );
}
