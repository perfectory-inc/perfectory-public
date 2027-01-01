// @vitest-environment node

import { NextRequest } from "next/server";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { COOKIE, heldBy, signedInAs, web } from "../web-session";

vi.mock("@perfectory/web-session", async (original) =>
  (await import("../web-session")).mocked(original),
);
vi.mock("next/headers", () => ({ headers: async () => new Headers() }));
vi.mock("@/lib/platform/role-token", () => ({ roleToken: async () => "the-web-itself" }));

const { POST } = await import("@/app/api/auth/logout/route");

function signedInRequest(returnTo?: string) {
  const body = new FormData();
  if (returnTo) body.set("returnTo", returnTo);
  return new NextRequest("http://localhost:3000/api/auth/logout", {
    method: "POST",
    body,
    headers: { cookie: COOKIE },
  });
}

describe("logout route", () => {
  const fetchMock = vi.fn();

  beforeEach(() => {
    vi.resetAllMocks();
    vi.stubGlobal("fetch", fetchMock);
    fetchMock.mockResolvedValue(new Response(null, { status: 204 }));
    signedInAs(heldBy("user_1"));
  });

  it("ends this browser's session, and goes on to the issuer's page when there is one to go to", async () => {
    const response = await POST(signedInRequest());

    expect(web.end).toHaveBeenCalledExactlyOnceWith("cookie_1");
    expect(response.status).toBe(302);
    expect(response.headers.get("location")).toContain("https://auth.example.test/end");
    expect(response.headers.get("set-cookie")).toBe(web.signedOutCookie);
  });

  it("sends one who logs in again as another account back to where they were, on this site only", async () => {
    const response = await POST(signedInRequest("/listings?p=listing.l1"));
    expect(web.end).toHaveBeenCalledExactlyOnceWith("cookie_1");
    expect(response.headers.get("location")).toBe("/login?returnTo=%2Flistings%3Fp%3Dlisting.l1");
    expect(response.headers.get("set-cookie")).toBe(web.signedOutCookie);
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
      expect(response.headers.get("set-cookie")).toBe(web.signedOutCookie);
      const [address, init] = fetchMock.mock.lastCall as [string, RequestInit];
      expect(address).toMatch(/[^/]\/v1\/sign-out$/);
      expect(init.body).toBe('{"sub":"user_1"}');
    }
    expect(warned).toHaveBeenCalledTimes(2);
  });

  it("goes home, recording nobody, when no one was signed in", async () => {
    signedInAs(null);

    const response = await POST(signedInRequest());

    expect(response.headers.get("location")).toBe("/");
    expect(fetchMock).not.toHaveBeenCalled();
  });
});
