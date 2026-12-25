// @vitest-environment node

import { myStanding } from "@perfectory/platform/member";
import { beforeEach, expect, it, vi } from "vitest";
import { env } from "@/lib/env";

const held = vi.hoisted(() => ({ sid: vi.fn(), getSession: vi.fn() }));
vi.mock("next/headers", () => ({ cookies: async () => ({ get: held.sid }) }));
vi.mock("@/lib/session/store", () => ({ deleteSession: vi.fn(), getSession: held.getSession }));
vi.mock("@/lib/session/refresh", () => ({
  freshSession: async (_sid: string, session: unknown) => session,
}));

const { memberClient } = await import("@/lib/platform/server");

const upstream = vi.fn<typeof fetch>(async () => Response.json({ is_member: true }));
beforeEach(() => vi.stubGlobal("fetch", upstream));

it("reads the member service as the person who asked for the page", async () => {
  held.sid.mockReturnValue({ value: "sid_1" });
  held.getSession.mockResolvedValue({ jti: "jti_1", access_token: "theirs" });
  const client = await memberClient();
  expect((await myStanding({ client: client ?? undefined })).data).toEqual({ is_member: true });
  const [address, init] = upstream.mock.calls[0] ?? [];
  expect(String(address)).toBe(`${env.FOUNDATION_PLATFORM_MEMBER_API_URL}/v1/me/standing`);
  expect(new Headers(init?.headers).get("authorization")).toBe("Bearer theirs");
});

it("is no client at all when nobody is signed in", async () => {
  held.sid.mockReturnValue(undefined);
  expect(await memberClient()).toBeNull();
});
