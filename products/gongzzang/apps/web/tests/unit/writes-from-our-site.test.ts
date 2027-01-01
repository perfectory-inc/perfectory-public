// @vitest-environment node

import { unstable_doesMiddlewareMatch as proxyRuns } from "next/experimental/testing/server";
import { NextRequest } from "next/server";
import { beforeEach, expect, it, vi } from "vitest";
import { siteOrigin } from "@/lib/site-origin";
import { COOKIE, heldBy, signedInAs } from "../web-session";

vi.mock("@/lib/ratelimit", () => ({ checkRate: () => true }));
vi.mock("@perfectory/web-session", async (original) =>
  (await import("../web-session")).mocked(original),
);

const { config, proxy } = await import("@/proxy");

type Headers = Record<string, string>;

const OURS: Headers[] = [{ "sec-fetch-site": "same-origin" }, { origin: siteOrigin() }];
const ELSEWHERE: Headers[] = [
  { "sec-fetch-site": "cross-site", origin: "https://elsewhere.example" },
  { "sec-fetch-site": "same-site", origin: "http://other.localhost:3000" },
  { "sec-fetch-site": "cross-site", origin: "null" },
  { origin: "https://elsewhere.example" },
  {},
];

// Each route there is that changes something, found where Next.js finds it.
const files = Object.entries(import.meta.glob<object>("/app/**/route.ts"));
const found = await Promise.all(
  files.map(async ([file, load]) => {
    const path = file.replace(/^\/app|\/route\.ts$/g, "").replace(/\[[^\]]+\]/g, "x");
    const exported = Object.keys(await load());
    const writes = ["DELETE", "PATCH", "POST", "PUT"].filter((name) => exported.includes(name));
    return writes.map((method): [string, string] => [method, path]);
  }),
);
const WRITES = found.flat();

/** What a signed-in member's browser is told before any route runs: "open" when the way to it is. */
async function atTheDoor(method: string, path: string, from: Headers) {
  const url = `${siteOrigin()}${path}`;
  const headers = { cookie: COOKIE, ...from };
  if (!proxyRuns({ config, url, headers })) return "open";
  const answer = await proxy(new NextRequest(url, { method, headers }));
  return answer.headers.has("x-middleware-next") ? "open" : answer.status;
}

beforeEach(() => signedInAs(heldBy("user_1")));

it("finds the routes", () => {
  expect(WRITES).toContainEqual(["POST", "/api/auth/login"]);
  expect(WRITES).toContainEqual(["DELETE", "/api/platform/x"]);
});

it.each([...WRITES, ["POST", "/api/not-written-yet"], ["POST", "/listings"]])(
  "takes %s %s from a page of ours alone",
  async (method, path) => {
    for (const from of OURS)
      expect([from, await atTheDoor(method, path, from)]).toEqual([from, "open"]);
    for (const from of ELSEWHERE)
      expect([from, await atTheDoor(method, path, from)]).toEqual([from, 403]);
  },
);

it.each(["/listings", "/api/platform/v1/listings"])("opens %s from anywhere", async (path) => {
  for (const from of [...OURS, ...ELSEWHERE])
    expect([from, await atTheDoor("GET", path, from)]).toEqual([from, "open"]);
});

it("does not run on what a page of ours asks the relay, and runs on all else", () => {
  const runs = (path: string) =>
    proxyRuns({ config, url: path, headers: { "sec-fetch-site": "same-origin" } });
  expect(runs("/api/platform/v1/me")).toBe(false);
  for (const path of ["/listings", "/me", "/api/auth/sign-in", "/api/platforms"])
    expect([path, runs(path)]).toEqual([path, true]);
});
