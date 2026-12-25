// @vitest-environment node

import { NextRequest } from "next/server";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { COOKIE, heldBy, signedInAs, web } from "../web-session";

vi.mock("@perfectory/web-session", async (original) =>
  (await import("../web-session")).mocked(original),
);

const { POST } = await import("@/app/api/auth/logout/route");

const signedInRequest = () =>
  new NextRequest("http://localhost:3000/api/auth/logout", {
    method: "POST",
    headers: { cookie: COOKIE },
  });

describe("logout route", () => {
  const fetchMock = vi.fn();

  beforeEach(() => {
    vi.resetAllMocks();
    vi.stubGlobal("fetch", fetchMock);
    signedInAs(heldBy("user_1"));
  });

  it("ends this browser's session and goes on to the issuer's sign-out", async () => {
    fetchMock.mockResolvedValue(new Response(null, { status: 204 }));

    const response = await POST(signedInRequest());

    expect(web.end).toHaveBeenCalledExactlyOnceWith("cookie_1");
    expect(response.status).toBe(302);
    expect(response.headers.get("location")).toContain("https://auth.example.test/end");
    expect(response.headers.get("set-cookie")).toBe(web.signedOutCookie);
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
