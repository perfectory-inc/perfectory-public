// @vitest-environment node

import type { ReactElement } from "react";
import { beforeEach, expect, it, vi } from "vitest";

const HERE = "/listings?p=listing.l1";
const jar = vi.hoisted(() => new Map<string, string>());
const sent = vi.hoisted(() => new Headers());
vi.mock("next/headers", () => ({
  headers: async () => sent,
  cookies: async () => ({ get: (name: string) => jar.has(name) && { value: jar.get(name) } }),
}));
vi.mock("next/navigation", () => ({
  redirect: (to: string) => {
    throw new Error(`to ${to}`);
  },
  useRouter: vi.fn(),
  usePathname: vi.fn(),
}));
vi.mock("@/lib/platform/server", () => ({ memberClient: async () => ({}) }));
vi.mock("@/lib/data/membership", async (original) => ({
  ...(await original<object>()),
  readMembership: async () => ({ state: "none" }),
}));
vi.mock("@perfectory/platform/member", async (original) => ({
  ...(await original<object>()),
  me: async () => ({ data: {} }),
}));
vi.mock("@/lib/auth/sign-in", async (original) => ({
  ...(await original<object>()),
  signInStep: async () => ({ status: 200, body: { idps: [] } }),
}));

const { default: LoginPage } = await import("@/app/(public)/login/page");
const { Frame } = await import("@/screens/frame/frame");
const { AUTH_STATE_COOKIE_NAME, sealAuthState } = await import("@/lib/session/cookie");
const { HERE_HEADER } = await import("@/lib/url");

beforeEach(() => {
  jar.clear();
  sent.set(HERE_HEADER, HERE);
});

it("sends one who signed in with a social account to join, and says where to go after", async () => {
  const page = Frame({ session: { sub: "s" } as never, children: null });
  await expect(page).rejects.toThrow("to /sign-up?returnTo=%2Flistings%3Fp%3Dlisting.l1");
});

it("knows where the sign-in began though the login server's address does not say", async () => {
  const returnTo = async (query: Record<string, string>) => {
    const page = (await LoginPage({ searchParams: Promise.resolve(query) })) as ReactElement;
    return (page.props as { returnTo: string }).returnTo;
  };
  expect(await returnTo({ authRequest: "r" })).toBe("/me");
  jar.set(
    AUTH_STATE_COOKIE_NAME,
    await sealAuthState({ code_verifier: "v", state: "s", nonce: "n", return_to: HERE }),
  );
  expect(await returnTo({ authRequest: "r" })).toBe(HERE);
  expect(await returnTo({ authRequest: "r", returnTo: "/complexes" })).toBe("/complexes");
});
