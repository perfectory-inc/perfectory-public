// @vitest-environment node

import {
  CLIENT,
  fakeIssuer,
  ORG,
  PERSON,
  PROJECT,
  SECRET,
} from "@perfectory/web-session/fake-issuer";
import { NextRequest } from "next/server";
import { afterAll, beforeEach, expect, it, vi } from "vitest";

vi.mock("next/headers", () => ({ headers: async () => new Headers() }));
vi.mock("@/lib/platform/role-token", () => ({ roleToken: async () => "the-web-itself" }));

const issuer = await fakeIssuer();
// Before the imports: lib/env.ts reads the environment once, when it is first imported.
vi.stubEnv("ZITADEL_ISSUER", issuer.base);
vi.stubEnv("ZITADEL_CLIENT_ID", CLIENT);
vi.stubEnv("ZITADEL_CLIENT_SECRET", SECRET);
vi.stubEnv("ZITADEL_AUDIENCE", PROJECT);
vi.stubEnv("ZITADEL_ORGANIZATION_ID", ORG);

const { GET: callback } = await import("@/app/api/auth/callback/route");
const { POST: login } = await import("@/app/api/auth/login/route");
const { POST: logout } = await import("@/app/api/auth/logout/route");
const { __resetDbForTest } = await import("@/lib/session/db");
const { proxy } = await import("@/proxy");
const { emptySessionTables } = await import("./db");

const SITE = "http://localhost:3000";

beforeEach(emptySessionTables);
afterAll(async () => {
  vi.unstubAllEnvs();
  await issuer.close();
  await __resetDbForTest();
});

/** The `name=value` pairs a browser keeps of an answer. */
const kept = (answer: Response) =>
  answer.headers
    .getSetCookie()
    .filter((cookie) => !cookie.includes("Max-Age=0"))
    .map((cookie) => cookie.split(";")[0])
    .join("; ");

it("signs a member in for the pages that need one, until they sign out", async () => {
  const away = await login(
    new NextRequest(`${SITE}/api/auth/login`, { method: "POST", body: new FormData() }),
  );
  const query = issuer.visit(away.headers.get("location") ?? "");
  // The members' organization at the issuer: its login policy, providers and registration.
  expect(query.get("scope")).toContain(`urn:zitadel:iam:org:id:${ORG}`);
  expect(query.get("redirect_uri")).toBe(`${SITE}/api/auth/callback`);

  const back = await callback(
    new NextRequest(`${SITE}/api/auth/callback?code=code-ok&state=${query.get("state")}`, {
      headers: { cookie: kept(away) },
    }),
  );
  expect(back.headers.get("location")).toBe("/me");
  const cookie = kept(back);

  // No role is asked for: whether they hold an office is the member service's answer.
  const open = async (path: string) =>
    (await proxy(new NextRequest(`${SITE}${path}`, { headers: { cookie } }))).status;
  expect([await open("/complexes/x"), await open("/listings/new")]).toEqual([200, 200]);

  // The issuer answers for itself; the member service, which keeps the record, is the one stood in for.
  const recorded: unknown[] = [];
  const { fetch } = globalThis;
  vi.stubGlobal("fetch", async (address: string, init: RequestInit) => {
    if (address.startsWith(issuer.base)) return fetch(address, init);
    recorded.push(init.body);
    return new Response(null);
  });
  const out = await logout(
    new NextRequest(`${SITE}/api/auth/logout`, { method: "POST", headers: { cookie } }),
  );
  vi.unstubAllGlobals();
  expect(recorded).toEqual([JSON.stringify({ sub: PERSON })]);
  expect(out.headers.get("location")).toBe("/");
  expect(issuer.ended).toEqual([PERSON]);
  expect(issuer.revoked).toEqual([issuer.refresh]);
  expect(await open("/complexes/x")).toBe(307);
});
