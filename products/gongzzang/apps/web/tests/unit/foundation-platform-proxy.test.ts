// @vitest-environment node

import { NextRequest } from "next/server";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { COOKIE, web } from "../web-session";

vi.mock("@/lib/ratelimit", () => ({
  checkRate: vi.fn(),
}));

vi.mock("@perfectory/web-session", async (original) =>
  (await import("../web-session")).mocked(original),
);

vi.mock("@/lib/map/vector-tile-manifest", () => ({
  resolveVectorTileAllowedOrigins: () => ["https://foundation-platform.example.com"],
}));

const { proxy } = await import("@/proxy");
const { checkRate } = await import("@/lib/ratelimit");
const checkRateMock = vi.mocked(checkRate);

describe("proxy public map access", () => {
  beforeEach(() => {
    checkRateMock.mockReset();
    checkRateMock.mockReturnValue(true);
    web.read.mockResolvedValue(null);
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
    checkRateMock.mockReturnValue(false);

    const res = await proxy(new NextRequest("http://localhost:3000/listings"));

    expect(res.status).toBe(429);
  });

  it("still sends the pages behind a sign-in to login", async () => {
    for (const path of ["/admin", "/complexes/x"]) {
      const res = await proxy(new NextRequest(`http://localhost:3000${path}`));

      expect(res.status, path).toBe(307);
      expect(new URL(res.headers.get("location") ?? "").pathname, path).toBe("/login");
    }
  });

  it("opens every page, and signs nobody out, while it cannot be read whose session it is", async () => {
    web.read.mockRejectedValue(new Error("connect ECONNREFUSED"));
    for (const path of [
      "/listings",
      "/listings?p=parcel:9999900000100120003.summary",
      "/complexes",
      "/me",
      "/me/listings",
      "/consents",
    ]) {
      const req = new NextRequest(`http://localhost:3000${path}`, { headers: { cookie: COOKIE } });
      const res = await proxy(req);

      expect([path, res.status]).toEqual([path, 200]);
      expect(res.headers.get("set-cookie"), path).toBeNull();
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

  it("holds a production page to the same CSP whatever host name it is opened on", async () => {
    vi.stubEnv("NODE_ENV", "production");
    try {
      const productionReq = new NextRequest("http://localhost:3900/login");
      const productionRes = await proxy(productionReq);
      const productionCsp = productionRes.headers.get("content-security-policy") ?? "";

      expect(cspDirective(productionCsp, "script-src")).not.toContain(" http:");
      expect(cspDirective(productionCsp, "img-src")).not.toContain(" http:");
      expect(cspDirective(productionCsp, "connect-src")).not.toContain(" http: ");
      // The gl SDK fetches its style JSON from map.pstatic.net; without this the map stays blank.
      expect(cspDirective(productionCsp, "connect-src")).toContain("https://*.pstatic.net");
      // A listing photo's presigned PUT; no picture is read from there.
      expect(cspDirective(productionCsp, "connect-src")).toContain(
        "https://*.r2.cloudflarestorage.com",
      );
      expect(cspDirective(productionCsp, "img-src")).not.toContain("r2.cloudflarestorage.com");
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
