// @vitest-environment node

import { NextRequest } from "next/server";
import { afterAll, beforeEach, describe, expect, it } from "vitest";
import { SID_COOKIE_NAME } from "@/lib/session/cookie";
import { __resetDbForTest } from "@/lib/session/db";
import { createSession } from "@/lib/session/store";
import { HERE_HEADER } from "@/lib/url";
import { proxy } from "@/proxy";
import { emptySessionTables } from "./db";

async function signedIn(): Promise<string> {
  return createSession(
    {
      sub: "u_1",
      jti: "j_1",
      roles: [],
      access_token: "at",
      refresh_token: "rt",
      id_token: "it",
      exp: Math.floor(Date.now() / 1000) + 300,
    },
    300,
  );
}

describe("proxy", () => {
  beforeEach(async () => {
    await emptySessionTables();
  });

  afterAll(() => __resetDbForTest());

  it("allows public paths without sid", async () => {
    const req = new NextRequest("http://localhost:3000/login");
    const res = await proxy(req);
    expect(res.status).toBe(200);
    expect(res.headers.get("content-security-policy")).toContain("default-src 'self'");
  });

  it("redirects root to the listings app entry", async () => {
    const req = new NextRequest("http://localhost:3000/");
    const res = await proxy(req);
    expect(res.status).toBe(307);
    expect(res.headers.get("location")).toBe("http://localhost:3000/listings");
  });

  it("redirects unauthenticated to /login with returnTo", async () => {
    const req = new NextRequest("http://localhost:3000/complexes/x?p=parcel");
    const res = await proxy(req);
    expect(res.status).toBe(307);
    expect(res.headers.get("location")).toContain("/login?returnTo=%2Fcomplexes%2Fx%3Fp%3Dparcel");
  });

  it.each(["/me", "/me/business", "/me/listings", "/listings/new"])(
    "lets %s open at its address, where the members' layout says to log in",
    async (path) => {
      const res = await proxy(new NextRequest(`http://localhost:3000${path}`));
      expect(res.status).toBe(200);
      expect(res.headers.get("x-middleware-rewrite")).toBeNull();
      expect(res.headers.get("content-security-policy")).toContain("default-src 'self'");
    },
  );

  it("tells the page its own address, whatever the browser says", async () => {
    const res = await proxy(
      new NextRequest("http://localhost:3000/listings?p=listing.l1", {
        headers: { [HERE_HEADER]: "/elsewhere" },
      }),
    );
    expect(res.headers.get(`x-middleware-request-${HERE_HEADER}`)).toBe("/listings?p=listing.l1");
  });

  it("opens an invite to one who is not signed in", async () => {
    const res = await proxy(new NextRequest("http://localhost:3000/invite/K7QM2XRD"));
    expect(res.status).toBe(200);
    expect(res.headers.get("x-middleware-rewrite")).toBeNull();
  });

  it("lets a signed-in member with no role reach the listing pages — the office is the member service's answer", async () => {
    for (const path of ["/listings/new", "/me/listings/listing_1"]) {
      const sid = await signedIn();
      const req = new NextRequest(`http://localhost:3000${path}`, {
        headers: { cookie: `${SID_COOKIE_NAME}=${sid}` },
      });

      const res = await proxy(req);

      expect(res.status).toBe(200);
    }
  });

  it("rate limits one address", async () => {
    const post = () =>
      proxy(
        new NextRequest("http://localhost:3000/api/auth/sign-in/password/new", {
          method: "POST",
          headers: { "x-forwarded-for": "1.2.3.4" },
        }),
      );
    for (let i = 0; i < 30; i++) expect((await post()).status).not.toBe(429);
    expect((await post()).status).toBe(429);
  });
});
