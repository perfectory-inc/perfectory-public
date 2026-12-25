// @vitest-environment node

import { NextRequest } from "next/server";
import { afterEach, describe, expect, it, vi } from "vitest";

const query = vi.fn(async (_sql: string, _values: unknown[]) => ({
  rows: [{ weighted: Number.POSITIVE_INFINITY }],
}));
vi.mock("@/lib/session/db", () => ({ getDb: () => ({ query }) }));
vi.mock("@/lib/session/store", () => ({ getSession: vi.fn() }));

const { proxy } = await import("@/proxy");
const { GET: callback } = await import("@/app/api/auth/callback/route");

const SITE = "https://web.example.test";
const TAB = { "sec-fetch-dest": "document" };

function ask(path: string, method: string, headers: Record<string, string>) {
  return proxy(new NextRequest(`${SITE}${path}`, { method, headers }));
}

afterEach(() => query.mockClear());

describe("too many requests from one address", () => {
  it("sends a person's form to the page that says so, with the page they posted from to try again", async () => {
    const from = "/login?returnTo=%2Flistings%2Fnew";
    const res = await ask("/api/auth/login", "POST", { ...TAB, referer: `${SITE}${from}` });

    expect(res.status).toBe(303);
    const to = new URL(res.headers.get("location") ?? "", SITE);
    expect(to.pathname).toBe("/busy");
    expect(to.searchParams.get("to")).toBe(from);
  });

  it("offers the sign-in page when the form names no page, and never another site", async () => {
    const none = await ask("/api/auth/login", "POST", TAB);
    const other = await ask("/api/auth/login", "POST", {
      ...TAB,
      referer: "https://elsewhere.example.test/listings",
    });

    expect(new URL(none.headers.get("location") ?? "", SITE).searchParams.get("to")).toBe("/login");
    expect(new URL(other.headers.get("location") ?? "", SITE).searchParams.get("to")).toBe(
      "/listings",
    );
  });

  it.each(["/api/auth/callback?code=c&state=s", "/listings?p=listing%3A1.summary"])(
    "sends an opened address (%s) there too, to try the whole same address again",
    async (path) => {
      const res = await ask(path, "GET", TAB);

      expect(res.status).toBe(303);
      const to = new URL(res.headers.get("location") ?? "", SITE);
      expect(to.pathname).toBe("/busy");
      expect(to.searchParams.get("to")).toBe(path);
    },
  );

  it("answers a script or a crawler with the 429 in UTF-8, naming only the path", async () => {
    const res = await ask("/api/auth/logout/everywhere?x=1", "POST", { accept: "text/html" });

    expect(res.status).toBe(429);
    expect(res.headers.get("content-type")).toBe("application/problem+json; charset=utf-8");
    expect(await res.json()).toMatchObject({
      status: 429,
      instance: "/api/auth/logout/everywhere",
    });
  });

  it("does not count the page itself", async () => {
    const res = await ask("/busy?to=%2Flogin", "GET", TAB);

    expect(res.status).toBe(200);
    expect(query).not.toHaveBeenCalled();
  });
});

describe("coming back from the sign-in without a sign-in under way", () => {
  it("shows the login page, not a problem document", async () => {
    const res = await callback(new NextRequest(`${SITE}/api/auth/callback?code=c&state=s`));

    expect(res.status).toBe(303);
    expect(res.headers.get("location")).toBe("/login?error=gone");
  });
});

describe("how many a minute", () => {
  it.each([
    ["/api/auth/sign-in", 300, "/api/auth/sign-in"],
    ["/api/auth/withdraw", 300, "/api/auth/withdraw"],
    ["/api/auth/sign-in/password/new", 30, "/api/auth/sign-in/password/new"],
    ["/api/auth/sign-in/password/ne%77", 30, "/api/auth/sign-in/password/new"],
    ["/api/%61uth/sign-in", 300, "/api/auth/sign-in"],
    ["/api/auth/none-of-ours", 300, "/api/auth"],
    ["/listings", 1200, "/listings"],
    ["/listings/new", 1200, "/listings"],
    ["/complexes", 1200, "/complexes"],
  ])("%s: %i from one address, counted as %s", async (path, limit, as) => {
    const counted = async (weighted: number) => {
      query.mockResolvedValueOnce({ rows: [{ weighted }] });
      return (await ask(path, "GET", { "x-forwarded-for": "forged, 192.0.2.7" })).status;
    };
    expect(await counted(limit)).not.toBe(429);
    expect(await counted(limit + 0.1)).toBe(429);
    expect(query.mock.lastCall).toEqual([expect.any(String), [`web:${as}:192.0.2.7`, 60]]);
  });
});
