// @vitest-environment node

import { NextRequest } from "next/server";
import { afterAll, beforeEach, describe, expect, it } from "vitest";
import { __resetDbForTest } from "@/lib/session/db";
import { HERE_HEADER } from "@/lib/url";
import { proxy } from "@/proxy";
import { emptySessionTables } from "./db";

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
    expect(res.headers.get("content-security-policy")).toContain("object-src 'none'");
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

  it("answers with the edge's number for the request, whatever number the browser says", async () => {
    const numbered = async (headers: Record<string, string>) => {
      const address = "http://localhost:3000/api/auth/withdraw";
      const res = await proxy(new NextRequest(address, { method: "POST", headers }));
      return res.headers.get("x-request-id");
    };
    const made = { "sec-fetch-site": "same-origin", "x-request-id": "made-up" };
    expect(await numbered({ ...made, "cf-ray": "8f1c2ab-ICN" })).toBe("8f1c2ab-ICN");
    expect(await numbered(made)).toMatch(/^[0-9a-f-]{36}$/);
  });

  it.each([
    "/invite/K7QM2XRD",
    "/identity-return?web_transaction_id=a",
    "/terms?of=a",
    "/privacy",
    "/company",
    "/sources",
  ])("opens %s to one who is not signed in", async (path) => {
    const res = await proxy(new NextRequest(`http://localhost:3000${path}`));
    expect(res.status).toBe(200);
    expect(res.headers.get("x-middleware-rewrite")).toBeNull();
  });

  it("rate limits one address", async () => {
    const post = () =>
      proxy(
        new NextRequest("http://localhost:3000/api/auth/sign-in/password/new", {
          method: "POST",
          headers: { "sec-fetch-site": "same-origin", "x-forwarded-for": "1.2.3.4" },
        }),
      );
    for (let i = 0; i < 30; i++) expect((await post()).status).not.toBe(429);
    expect((await post()).status).toBe(429);
  });
});
