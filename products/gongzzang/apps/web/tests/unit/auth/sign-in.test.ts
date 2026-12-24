// @vitest-environment node

import { beforeEach, expect, it, vi } from "vitest";

const upstream = vi.fn<typeof fetch>();
vi.stubEnv("FOUNDATION_PLATFORM_MEMBER_SIGN_IN_CALLER", "the-web-itself");
const { env } = await import("@/lib/env");
const { failureOf, signInStep } = await import("@/lib/auth/sign-in");

beforeEach(() => {
  upstream.mockReset();
  vi.stubGlobal("fetch", upstream);
});

it("asks the member service itself, by this web's secret", async () => {
  upstream.mockResolvedValue(Response.json({ callback_url: "https://app.test/" }));
  const answer = await signInStep("password", { login_name: "a", password: "b" });
  expect(answer).toEqual({ status: 200, body: { callback_url: "https://app.test/" } });
  const [address, init] = upstream.mock.calls[0] ?? [];
  expect(address).toBe(`${env.FOUNDATION_PLATFORM_MEMBER_API_URL}/v1/sign-in/password`);
  expect(new Headers(init?.headers).get("authorization")).toBe("Bearer the-web-itself");
  expect(init?.body).toBe('{"login_name":"a","password":"b"}');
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
