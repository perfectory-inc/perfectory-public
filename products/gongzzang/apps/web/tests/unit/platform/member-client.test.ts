// @vitest-environment node

import { myStanding } from "@perfectory/platform/member";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { env } from "@/lib/env";
import { heldBy, signedInAs, web } from "../../web-session";

const jar = vi.hoisted(() => ({ get: vi.fn() }));
const page = vi.hoisted(() => new Headers({ "x-request-id": "mine", "cf-ray": "9f1c0d-ICN" }));
vi.mock("next/headers", () => ({ cookies: async () => jar, headers: async () => page }));
vi.mock("@perfectory/web-session", async (original) =>
  (await import("../../web-session")).mocked(original),
);

const { memberClient, sendFor } = await import("@/lib/platform/server");

const upstream = vi.fn<typeof fetch>(async () => Response.json({ is_member: true }));
beforeEach(() => {
  vi.stubGlobal("fetch", upstream);
  signedInAs(heldBy("user_1", "theirs"));
});
afterEach(() => vi.useRealTimers());

it("reads the member service as the person who asked for the page", async () => {
  jar.get.mockReturnValue({ value: "cookie_1" });
  const client = await memberClient();
  expect((await myStanding({ client: client ?? undefined })).data).toEqual({ is_member: true });
  const [address, init] = upstream.mock.calls[0] ?? [];
  expect(String(address)).toBe(`${env.FOUNDATION_PLATFORM_MEMBER_API_URL}/v1/me/standing`);
  const sent = new Headers(init?.headers);
  expect(sent.get("authorization")).toBe("Bearer theirs");
  // By the number the edge gave the page, which a visitor cannot choose.
  expect(sent.get("x-request-id")).toBe("9f1c0d-ICN");
});

it("is no client at all when nobody is signed in", async () => {
  jar.get.mockReturnValue(undefined);
  expect(await memberClient()).toBeNull();
});

it("does not take one whose session cannot be read for nobody", async () => {
  jar.get.mockReturnValue({ value: "cookie_1" });
  web.open.mockResolvedValue({ state: "unavailable" });
  await expect(memberClient()).rejects.toThrow("not known");
});

it("holds nothing of a call once its answer is read, or none came", async () => {
  vi.useFakeTimers();
  const answer = await sendFor(null, "http://service.invalid/", {});
  expect(vi.getTimerCount()).toBe(1);
  await answer.text();
  await vi.waitFor(() => expect(vi.getTimerCount()).toBe(0));

  upstream.mockRejectedValueOnce(new TypeError("fetch failed"));
  await expect(sendFor(null, "http://service.invalid/", {})).rejects.toThrow("fetch failed");
  expect(vi.getTimerCount()).toBe(0);
});
