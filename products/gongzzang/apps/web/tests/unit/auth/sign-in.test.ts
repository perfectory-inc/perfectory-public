// @vitest-environment node

import { NextRequest } from "next/server";
import { beforeEach, expect, it, vi } from "vitest";

const upstream = vi.fn<typeof fetch>();
vi.mock("next/headers", () => ({ headers: async () => new Headers() }));
vi.mock("@/lib/platform/role-token", () => ({ roleToken: async () => "the-web-itself" }));
const { env } = await import("@/lib/env");
const { failureOf, KNOWN_BROWSER_COOKIE_NAME, signInStep } = await import("@/lib/auth/sign-in");
const { POST } = await import("@/app/api/auth/sign-in/route");

beforeEach(() => {
  upstream.mockReset();
  vi.stubGlobal("fetch", upstream);
});

it("asks the member service itself, by this web's role", async () => {
  upstream.mockResolvedValue(Response.json({ callback_url: "https://app.test/" }));
  const answer = await signInStep("password", { login_name: "a", password: "b" });
  expect(answer).toEqual({ status: 200, body: { callback_url: "https://app.test/" } });
  const [address, init] = upstream.mock.calls[0] ?? [];
  expect(address).toBe(`${env.FOUNDATION_PLATFORM_MEMBER_API_URL}/v1/sign-in/password`);
  expect(new Headers(init?.headers).get("authorization")).toBe("Bearer the-web-itself");
  expect(init?.body).toBe('{"login_name":"a","password":"b"}');
});

it("keeps what this browser is known by, and gives it with the next password", async () => {
  const form = () => new URLSearchParams({ authRequest: "V2_1", loginName: "a", password: "b" });
  const ask = (cookie = "") =>
    POST(
      new NextRequest("https://app.test/api/auth/sign-in", {
        method: "POST",
        headers: { cookie },
        body: form(),
      }),
    );
  upstream.mockResolvedValueOnce(
    Response.json({ callback_url: "https://app.test/", known_browser: "nonce.word" }),
  );
  const [cookie = "", ...held] = (await ask()).headers.get("set-cookie")?.split("; ") ?? [];
  expect(cookie).toBe(`${KNOWN_BROWSER_COOKIE_NAME}=nonce.word`);
  expect(held).toEqual(expect.arrayContaining(["HttpOnly", "SameSite=Strict", "Path=/api/auth/"]));

  upstream.mockResolvedValueOnce(Response.json({ code: "resting_today" }, { status: 429 }));
  const refused = await ask(cookie);
  expect(refused.headers.get("location")).toContain("error=resting_today");
  expect(refused.headers.get("set-cookie")).toBeNull();
  const sent = upstream.mock.calls.map(([, init]) => JSON.parse(String(init?.body)).known_browser);
  expect(sent).toEqual([undefined, "nonce.word"]);
});

it("says what was wrong as the service said it, once", async () => {
  upstream.mockResolvedValue(Response.json({ code: "wrong" }, { status: 422 }));
  expect(failureOf(await signInStep("password", {}))).toBe("wrong");
  expect(upstream).toHaveBeenCalledTimes(1);
});

it("says the sign-in is not there when the service does not answer, and does not try again", async () => {
  vi.spyOn(console, "error").mockImplementation(() => undefined);
  upstream.mockRejectedValue(new TypeError("fetch failed"));
  expect(failureOf(await signInStep("password", {}))).toBe("unavailable");
  expect(upstream).toHaveBeenCalledTimes(1);
});
