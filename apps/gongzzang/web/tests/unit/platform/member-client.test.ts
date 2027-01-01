// @vitest-environment node

import { myStanding } from "@perfectory/platform/member";
import { beforeEach, expect, it, vi } from "vitest";
import { env } from "@/lib/env";
import { heldBy, signedInAs } from "../../web-session";

const jar = vi.hoisted(() => ({ get: vi.fn() }));
vi.mock("next/headers", () => ({ cookies: async () => jar }));
vi.mock("@perfectory/web-session", async (original) =>
  (await import("../../web-session")).mocked(original),
);

const { memberClient } = await import("@/lib/platform/server");

const upstream = vi.fn<typeof fetch>(async () => Response.json({ is_member: true }));
beforeEach(() => {
  vi.stubGlobal("fetch", upstream);
  signedInAs(heldBy("user_1", "theirs"));
});

it("reads the member service as the person who asked for the page", async () => {
  jar.get.mockReturnValue({ value: "cookie_1" });
  const client = await memberClient();
  expect((await myStanding({ client: client ?? undefined })).data).toEqual({ is_member: true });
  const [address, init] = upstream.mock.calls[0] ?? [];
  expect(String(address)).toBe(`${env.FOUNDATION_PLATFORM_MEMBER_API_URL}/v1/me/standing`);
  expect(new Headers(init?.headers).get("authorization")).toBe("Bearer theirs");
});

it("is no client at all when nobody is signed in", async () => {
  jar.get.mockReturnValue(undefined);
  expect(await memberClient()).toBeNull();
});
