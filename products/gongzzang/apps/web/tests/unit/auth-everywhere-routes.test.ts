// @vitest-environment node

import { NextRequest } from "next/server";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { COOKIE, heldBy, signedInAs, web } from "../web-session";

vi.mock("@perfectory/web-session", async (original) =>
  (await import("../web-session")).mocked(original),
);

vi.mock("next/headers", () => ({ cookies: async () => ({ get: () => undefined }) }));

const { POST } = await import("@/app/api/auth/withdraw/route");
const { POST: signOut } = await import("@/app/api/auth/logout/everywhere/route");
const { GET: browsers, DELETE: signOutOne } = await import("@/app/api/auth/browsers/route");
const { POST: start } = await import("@/app/api/auth/sign-in/identity/route");
const { POST: find } = await import("@/app/api/auth/sign-in/identity/finish/route");
const { POST: startSignUp } = await import("@/app/api/auth/sign-up/identity/route");
const { POST: join } = await import("@/app/api/auth/sign-up/identity/finish/route");
const { POST: set } = await import("@/app/api/auth/sign-in/password/new/route");

function signedInRequest() {
  return new NextRequest("http://localhost:3000/api/auth/withdraw", {
    method: "POST",
    headers: { cookie: COOKIE },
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
    signedInAs(heldBy("user_1"));
  });

  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it("after the member API's 202, ends every session of the person and signs out", async () => {
    fetchMock
      .mockResolvedValueOnce(new Response(null, { status: 202 }))
      .mockResolvedValueOnce(new Response(null, { status: 204 }));

    const response = await POST(signedInRequest());

    const [address, init] = fetchMock.mock.calls[0] as [string, RequestInit];
    expect(address).toMatch(/[^/]\/v1\/me$/);
    expect(init.method).toBe("DELETE");
    expect(new Headers(init.headers).get("authorization")).toBe("Bearer first");
    expect(web.endAll).toHaveBeenCalledExactlyOnceWith("user_1");
    expect(response.status).toBe(200);
    expect((await response.json()).url).toContain("https://auth.example.test/end");
    expect(response.headers.get("set-cookie")).toBe(web.signedOutCookie);
  });

  it.each([
    [500, 502],
    [404, 502],
    [401, 401],
  ])("deletes nothing when the member API answers %i", async (upstream, expected) => {
    fetchMock.mockImplementation(async () => new Response(null, { status: upstream }));

    const response = await POST(signedInRequest());

    expect(response.status).toBe(expected);
    expect(web.endAll).not.toHaveBeenCalled();
    expect(response.headers.get("set-cookie")).toBeNull();
  });

  it("deletes nothing when the member API cannot be reached", async () => {
    fetchMock.mockRejectedValue(new Error("down"));

    const response = await POST(signedInRequest());

    expect(response.status).toBe(502);
    expect(web.endAll).not.toHaveBeenCalled();
  });

  it("asks for sign-in without a session", async () => {
    signedInAs(null);

    for (const route of [POST, signOut, browsers, signOutOne]) {
      expect((await route(signedInRequest())).status).toBe(401);
    }
    expect(fetchMock).not.toHaveBeenCalled();
    expect(web.endAll).not.toHaveBeenCalled();
  });

  it("signs a member out of every device and leaves the member as they are", async () => {
    fetchMock.mockResolvedValue(new Response(null, { status: 204 }));

    const response = await signOut(signedInRequest());

    // One call alone, which keeps the record of it.
    expect(fetchMock).toHaveBeenCalledExactlyOnceWith(
      expect.stringMatching(/[^/]\/v1\/sign-out$/),
      expect.objectContaining({ body: '{"sub":"user_1"}' }),
    );
    expect(web.end).toHaveBeenCalledExactlyOnceWith("cookie_1");
    expect(web.endAll).toHaveBeenCalledExactlyOnceWith("user_1");
    expect(response.headers.get("set-cookie")).toBe(web.signedOutCookie);
  });

  it("names the browsers a member is signed in with, and signs out of one", async () => {
    fetchMock.mockResolvedValue(new Response(null, { status: 204 }));
    const at = new Date("2099-01-01");
    const chrome =
      "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Safari/537.36";
    const times = { signedInAt: at, usedAt: at };
    web.browsers.mockResolvedValue([
      { id: "a", browser: chrome, here: true, ...times },
      { id: "b", browser: null, here: false, ...times },
    ]);
    const seen = await browsers(signedInRequest());
    expect(web.browsers).toHaveBeenCalledExactlyOnceWith("cookie_1", "user_1");
    const said = { signed_in_at: at.toISOString(), used_at: at.toISOString() };
    expect(await seen.json()).toEqual([
      { id: "a", system: "Windows", browser: "Chrome", here: true, ...said },
      { id: "b", system: null, browser: null, here: false, ...said },
    ]);

    web.endOne.mockImplementation(async (person, id) => person === "user_1" && id === "b");
    const ending = (id: string) =>
      signOutOne(
        new NextRequest(`http://localhost:3000/api/auth/browsers?id=${id}`, {
          method: "DELETE",
          headers: { cookie: COOKIE },
        }),
      );
    expect((await ending("b")).status).toBe(204);
    expect(fetchMock).toHaveBeenCalledTimes(1);
    // One that is gone already, or another person's.
    expect((await ending("c")).status).toBe(404);
    expect(fetchMock).toHaveBeenCalledTimes(1);
  });

  it.each([
    [200, { sub: "user_1" }, 204, [["user_1"]]],
    [422, { code: "password_weak" }, 422, []],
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
      expect(web.endAll.mock.calls).toEqual(ended);
      // Whose it was stays on the server, and the browser's value goes once it is used.
      expect(await response.text()).not.toContain("user_1");
      expect((response.headers.get("set-cookie") ?? "").includes("Max-Age=0")).toBe(status === 200);
    },
  );

  it("lets a person join at the address of joining alone", async () => {
    const passed: Record<string, unknown>[] = [];
    fetchMock.mockImplementation(async (_: string, init: RequestInit) => {
      passed.push(JSON.parse(String(init.body)));
      return Response.json({ auth_url: "https://window.test/", handle: "sealed" }, { status: 201 });
    });
    const started = await startSignUp(
      sending({ return_url: "http://localhost:3000/identity-return" }),
    );
    const cookie = (started.headers.get("set-cookie") ?? "").split(";")[0];
    const sent = { identity_token: "a-verification", consents: ["tos-1"] };

    await join(sending(sent, cookie));
    await find(sending(sent, cookie));

    expect(passed[1]).toMatchObject(sent);
    expect(passed[2]).toEqual({
      identity_token: "a-verification",
      browser: passed[1]?.browser,
    });
  });

  it("sets nothing for a browser that verified no one", async () => {
    const response = await set(sending({ proof: "a-proof", email: "", password: "" }));

    expect(response.status).toBe(422);
    expect(await response.json()).toEqual({ code: "identity_refused" });
    expect(fetchMock).not.toHaveBeenCalled();
  });
});
