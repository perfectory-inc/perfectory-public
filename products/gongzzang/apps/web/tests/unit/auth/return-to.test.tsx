// @vitest-environment node

import type { AskFirst } from "@perfectory/platform/member";
import { NextRequest } from "next/server";
import type { ReactElement } from "react";
import { beforeEach, expect, it, vi } from "vitest";
import { heldBy, web } from "../../web-session";

const HERE = "/listings?p=listing.l1";
const jar = vi.hoisted(() => new Map<string, string>());
const sent = vi.hoisted(() => new Headers());
const standing = vi.hoisted(() => ({ ask_first: "sign_up" as AskFirst | null }));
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
vi.mock("@perfectory/web-session", async (original) =>
  (await import("../../web-session")).mocked(original),
);
vi.mock("@/lib/platform/server", () => ({ memberClient: async () => ({}) }));
vi.mock("@/lib/data/membership", async (original) => ({
  ...(await original<object>()),
  readMembership: async () => ({ ...standing, terms: { required: [] } }),
}));
vi.mock("@perfectory/platform/member", async (original) => ({
  ...(await original<object>()),
  me: async () => ({ data: {} }),
  myMemberships: async () => ({ data: [] }),
}));
vi.mock("@/lib/auth/sign-in", async (original) => ({
  ...(await original<object>()),
  signInStep: async () => ({ status: 200, body: { idps: [] } }),
}));

const { GET: callback } = await import("@/app/api/auth/callback/route");
const { answerFirst } = await import("@/lib/session/answer-first");
const { default: LoginPage } = await import("@/app/(public)/login/page");
const { Frame } = await import("@/screens/frame/frame");
const { HERE_HEADER } = await import("@/lib/url");

beforeEach(() => {
  standing.ask_first = "sign_up";
  jar.clear();
  sent.set(HERE_HEADER, HERE);
});

it("sends one who signed in with a social account to join, and says where to go after", async () => {
  const page = Frame({ session: { sub: "s" } as never, children: null });
  await expect(page).rejects.toThrow("to /sign-up?returnTo=%2Flistings%3Fp%3Dlisting.l1");
});

it("opens the page of one nobody can name just now as of one signed in, and asks them nothing first", async () => {
  const page = (await Frame({ session: undefined, children: null })) as ReactElement;
  expect(page.props).toMatchObject({ signedIn: true });
});

it.each([
  ["come_back", "/come-back"],
  ["identity", "/identity"],
  ["consents", "/consents"],
] as const)("sends whom the server asks %s first there", async (asked, screen) => {
  standing.ask_first = asked;
  const page = Frame({ session: { sub: "s" } as never, children: null });
  await expect(page).rejects.toThrow(`to ${screen}?`);
});

it.each([
  ["with an email account just made", null],
  ["with a social account, before joining", "sign_up"],
  ["as a member already", null],
] as const)("brings one who signs in %s back to the listing", async (_who, asked) => {
  standing.ask_first = asked;
  web.finishSignIn.mockResolvedValue({
    outcome: "signed-in",
    session: heldBy("s"),
    returnTo: HERE,
    cookies: [],
  });
  const back = await callback(
    new NextRequest("http://localhost:3000/api/auth/callback?code=c&state=s"),
  );
  expect(back.headers.get("location")).toBe(HERE);

  const page = Frame({ session: { sub: "s" } as never, children: null });
  if (!asked) return void (await expect(page).resolves.toBeTruthy());
  const to = await page.catch((error: Error) => error.message);
  const returnTo = new URL(String(to).replace("to ", ""), "http://x").searchParams.get("returnTo");
  expect((await answerFirst("/sign-up", returnTo ?? undefined)).next).toBe(HERE);
});

it("knows where the sign-in began though the login server's address does not say", async () => {
  const returnTo = async (query: Record<string, string>) => {
    const page = (await LoginPage({ searchParams: Promise.resolve(query) })) as ReactElement;
    return (page.props as { returnTo: string }).returnTo;
  };
  expect(await returnTo({ authRequest: "r" })).toBe("/me");
  jar.set(web.signInCookieName, "browser_1");
  web.startedFrom.mockImplementation(async (cookie) => (cookie === "browser_1" ? HERE : undefined));
  expect(await returnTo({ authRequest: "r" })).toBe(HERE);
  expect(await returnTo({ authRequest: "r", returnTo: "/complexes" })).toBe("/complexes");
});
