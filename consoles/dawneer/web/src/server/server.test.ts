import { readFile } from "node:fs/promises";
import { createServer, type IncomingHttpHeaders, type ServerResponse } from "node:http";
import type { AddressInfo } from "node:net";
import { fakeIssuer, ORG, PERSON, PROJECT } from "@perfectory/web-session/fake-issuer";
import { NextRequest } from "next/server";
import { Pool } from "pg";
import { afterAll, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { DELETE as remove, GET as read, POST as write, PUT as put } from "../app/api/[api]/[...path]/route";
import { GET as whoami } from "../app/api/session/route";
import { GET as callback } from "../app/auth/callback/route";
import { GET as login } from "../app/auth/login/route";
import { POST as logout } from "../app/auth/logout/route";
import { arrived } from "./staff";

const ORIGIN = "https://console.example.test";
const ID = "00000000-0000-5000-8000-000000000001";
const ADDRESS = "192.0.2.7";

const later = vi.hoisted(() => ({ cookie: "", after: [] as Promise<unknown>[] }));
vi.mock("next/headers", () => ({ cookies: async () => ({ get: () => ({ value: later.cookie }) }), headers: async () => new Headers({ "cf-connecting-ip": "192.0.2.7" }) }));
vi.mock("next/server", async (original) => ({
  ...(await original<typeof import("next/server")>()),
  after: (work: Promise<unknown>) => later.after.push(work),
}));

type Asked = { method: string; url: string; headers: IncomingHttpHeaders; body: string };
/** Every service the console calls, in one: it answers with what it was asked. */
const services = {
  base: "",
  asked: [] as Asked[],
  noted: [] as { event: string; address: unknown; token: unknown }[],
  changedAt: null as string | null,
  answer: null as ((response: ServerResponse, body: string) => void) | null,
};
const server = createServer(async (request, response) => {
  const parts: Buffer[] = [];
  for await (const part of request) parts.push(part as Buffer);
  const { method = "", url = "", headers } = request;
  const body = Buffer.concat(parts).toString();
  const json = (answer: unknown) => response.writeHead(200, { "content-type": "application/json" }).end(JSON.stringify(answer));
  if (url === "/identity/v1/staff/password") return json({ changed_at: services.changedAt });
  if (url === "/v1/staff/sessions") {
    services.noted.push({ ...JSON.parse(body), address: headers["x-staff-address"], token: headers.authorization });
    return json({});
  }
  services.asked.push({ method, url, headers, body });
  return services.answer ? services.answer(response, body) : json({});
});

const db = new Pool({ connectionString: process.env.DATABASE_URL });
let issuer: Awaited<ReturnType<typeof fakeIssuer>>;
let genuine: typeof issuer;

beforeAll(async () => {
  await db.query(await readFile(new URL("../../../../../packages/web-session/session.sql", import.meta.url), "utf8"));
  await new Promise<void>((done) => server.listen(0, "127.0.0.1", done));
  services.base = `http://127.0.0.1:${(server.address() as AddressInfo).port}`;
  issuer = await fakeIssuer();
  genuine = { ...issuer };
  vi.stubEnv("DAWNEER_ZITADEL_ISSUER_URL", issuer.base);
  for (const name of ["FOUNDATION", "IDENTITY", "LISTING"]) vi.stubEnv(`DAWNEER_${name}_API_BASE_URL`, services.base);
});
afterAll(async () => {
  server.closeAllConnections();
  server.close();
  await Promise.all([issuer.close(), db.end()]);
});
beforeEach(async () => {
  await db.query("TRUNCATE open_session, pending_sign_in");
  Object.assign(issuer, genuine, { asked: [], revoked: [], ended: [] });
  Object.assign(services, { asked: [], noted: [], changedAt: null, answer: null });
  Object.assign(later, { cookie: "", after: [] });
  vi.spyOn(console, "error").mockImplementation(() => {});
  vi.spyOn(console, "warn").mockImplementation(() => {});
});

const ask = (path: string, { cookie, ...init }: { cookie?: string; method?: string; headers?: Record<string, string>; body?: string } = {}) =>
  new NextRequest(ORIGIN + path, { ...init, headers: { ...init.headers, ...(cookie && { cookie }) } });
const given = (response: Response, name: string) =>
  response.headers.getSetCookie().find((cookie) => cookie.startsWith(`${name}=`))?.split(";")[0];

/** The browser's way out to the issuer: what it is sent with, and the cookie that binds the way back. */
async function begin(response: Response) {
  expect(response.status).toBe(303);
  const query = issuer.visit(response.headers.get("location") ?? "");
  return { query, back: `/auth/callback?code=code-ok&state=${query.get("state")}`, cookie: given(response, "__Host-sign-in") ?? "" };
}

async function signIn() {
  const { back, cookie } = await begin(await login(ask("/auth/login?to=%2Fdeals%3Fshow%3Dmine")));
  const done = await callback(ask(back, { cookie, headers: { "cf-connecting-ip": ADDRESS } }));
  expect(done.headers.get("location")).toBe("/deals?show=mine");
  const session = given(done, "__Host-session") ?? "";
  later.cookie = session.split("=")[1] ?? "";
  const me = await (await whoami()).json();
  return { cookie: session, me, csrf: { "x-csrf": me.csrf as string } };
}

/** Asks the relay for `/api/<api>/<path>`. */
function relay(path: string, init: Parameters<typeof ask>[1] = {}) {
  const [api = "", ...rest] = path.split("/");
  const handler = { GET: read, POST: write, PUT: put, DELETE: remove }[init.method ?? "GET"] ?? read;
  return handler(ask(`/api/${path}`, init), { params: Promise.resolve({ api, path: rest }) });
}
const LIST = "foundation/lineage-review/items?limit=5";

describe("signing in", () => {
  it("opens nothing before it", async () => {
    expect((await whoami()).status).toBe(401);
    expect((await relay(LIST)).status).toBe(401);
    expect((await relay(LIST, { cookie: "__Host-session=made-up" })).status).toBe(401);
    expect((await logout(ask("/auth/logout", { method: "POST" }))).status).toBe(401);
    expect(services.asked).toEqual([]);
  });

  it("asks for the staff's organization and the project, and comes back to the page it began at", async () => {
    const { query } = await begin(await login(ask("/auth/login")));
    expect(query.get("redirect_uri")).toBe(`${ORIGIN}/auth/callback`);
    expect(query.get("scope")?.split(" ")).toEqual(
      expect.arrayContaining(["openid", "offline_access", `urn:zitadel:iam:org:id:${ORG}`, `urn:zitadel:iam:org:project:id:${PROJECT}:aud`]),
    );
    issuer.staffName = "한보기";
    const { me } = await signIn();
    expect(me).toMatchObject({ sub: PERSON, name: "한보기", email: "steward@example.test", roles: ["Admin"], gongzzang: "https://site.example.test", photos: new URL(services.base).origin });
    expect(Object.keys(me).sort()).toEqual(["csrf", "email", "ends_in_seconds", "gongzzang", "name", "photos", "roles", "sub"]);
    expect(me.ends_in_seconds).toBeGreaterThan(12 * 3600 - 10);
    expect(me.ends_in_seconds).toBeLessThanOrEqual(12 * 3600);
  });

  it.each(["https://elsewhere.example.test/", "//elsewhere.example.test", "/\\elsewhere.example.test", "/.//elsewhere.example.test", "/x/..//elsewhere.example.test", "javascript:alert(1)"])(
    "does not lead to %s",
    async (to) => {
      const { back, cookie } = await begin(await login(ask(`/auth/login?to=${encodeURIComponent(to)}`)));
      expect((await callback(ask(back, { cookie }))).headers.get("location")).toBe("/");
    },
  );

  it("signs nobody in with another browser's callback or an unknown one", async () => {
    const own = await begin(await login(ask("/auth/login")));
    for (const [path, cookie] of [
      [own.back, "__Host-sign-in=forged"],
      // A refused callback spends the sign-in.
      [own.back, own.cookie],
      ["/auth/callback?code=code-ok&state=forged", own.cookie],
    ] as const) {
      const refused = await callback(ask(path, { cookie }));
      expect(refused.headers.get("location")).toBe("/sign-in-failed");
      expect(given(refused, "__Host-session")).toBeUndefined();
    }
  });

  it.each([
    ["gave their credentials long ago", () => Object.assign(issuer, { kind: "stale" })],
    ["has another password since", () => Object.assign(services, { changedAt: new Date(Date.now() + 5000).toISOString() })],
  ])("asks whoever %s for them, once", async (_, set) => {
    set();
    const first = await begin(await login(ask("/auth/login?to=/deals")));
    const again = await callback(ask(first.back, { cookie: first.cookie }));
    expect(given(again, "__Host-session")).toBeUndefined();
    const second = await begin(again);
    expect(second.query.get("prompt")).toBe("login");
    // An issuer that answers without asking even then signs nobody in, and is not asked for ever.
    const refused = await callback(ask(second.back, { cookie: second.cookie }));
    expect(refused.headers.get("location")).toBe("/sign-in-failed");
  });
});

describe("a page", () => {
  it("comes with who opens it and what they may do with data, by one look at the session", async () => {
    expect(await arrived()).toEqual({ first: null });
    const { me } = await signIn();
    services.answer = (response, body) =>
      response.writeHead(200, { "content-type": "application/json" }).end(JSON.stringify({ decision: JSON.parse(body).action === "read" ? "allow" : "deny" }));
    const sees = vi.spyOn(Pool.prototype, "query");
    expect(await arrived()).toEqual({ first: { ...me, ends_in_seconds: expect.any(Number) }, rights: ["foundation.metadata/read"] });
    expect(sees).toHaveBeenCalledTimes(1);
    sees.mockRestore();
    expect(services.asked[0]).toMatchObject({ method: "POST", url: "/identity/v1/policy/decisions", headers: { authorization: `Bearer ${issuer.access}`, "x-staff-address": ADDRESS } });
  });

  it("opens for one the identity service does not know, and when it does not answer", async () => {
    await signIn();
    services.answer = (response) => response.writeHead(403).end();
    expect(await arrived()).toMatchObject({ first: { sub: PERSON }, rights: [] });
    services.answer = (response) => response.writeHead(500).end();
    expect(await arrived()).toEqual({ first: expect.objectContaining({ sub: PERSON }) });
    issuer.roles = [];
    expect(await arrived()).toEqual({ first: expect.objectContaining({ sub: PERSON }) });
  });
});

describe("the relay", () => {
  it("carries the session's token and who asks, by Cloudflare's word and not the browser's", async () => {
    const { cookie } = await signIn();
    const answer = await relay(LIST, { cookie, headers: { "cf-connecting-ip": ADDRESS, "x-staff-address": "198.51.100.9", "x-other": "x" } });
    expect(answer.status).toBe(200);
    expect(answer.headers.get("cache-control")).toBe("no-store");
    const [asked] = services.asked;
    expect(asked).toMatchObject({ method: "GET", url: "/catalog/v1/lineage-review/items?limit=5" });
    expect(asked?.headers).toMatchObject({ authorization: `Bearer ${issuer.access}`, "x-staff-address": ADDRESS });
    expect(asked?.headers).not.toHaveProperty("x-other");
    expect(asked?.headers).not.toHaveProperty("cookie");
    await relay(LIST, { cookie, headers: { "cf-connecting-ip": "not an address" } });
    expect(services.asked[1]?.headers).not.toHaveProperty("x-staff-address");
  });

  it("asks for a published document without the staff member's token", async () => {
    const { cookie } = await signIn();
    const path = "industrial-complexes/index/current.json";
    expect((await relay(`documents/${path}`)).status).toBe(401);
    expect((await relay(`documents/${path}`, { cookie, headers: { "cf-connecting-ip": ADDRESS } })).status).toBe(200);
    expect(services.asked).toEqual([expect.objectContaining({ url: `/v1/${path}` })]);
    expect(services.asked[0]?.headers).not.toHaveProperty("authorization");
    expect(services.asked[0]?.headers).not.toHaveProperty("x-staff-address");
  });

  it("passes no write but one of the console's own pages, and no address it does not list", async () => {
    const { cookie, csrf } = await signIn();
    const path = `foundation/lineage-review/items/${ID}/decisions`;
    const business = { "content-type": "application/json", "idempotency-key": "decide-key-0001", "if-match": '"7"' };
    const decide = (headers: Record<string, string>, body = "{}") => relay(path, { cookie, method: "POST", headers: { ...business, ...headers }, body });
    for (const headers of [{}, { "x-csrf": "wrong" }, { ...csrf, origin: "https://elsewhere.example.test" }])
      expect((await decide(headers)).status).toBe(403);
    expect((await relay(`listing/listings/${ID}/submit`, { cookie, method: "POST", headers: csrf })).status).toBe(404);
    expect((await relay(`foundation/lineage-review/items/${ID}/delete`, { cookie })).status).toBe(404);
    expect((await decide(csrf, "x".repeat(64 * 1024 + 1))).status).toBe(413);
    expect(services.asked).toEqual([]);

    expect((await decide({ ...csrf, origin: ORIGIN }, '{"a":1}')).status).toBe(200);
    expect(services.asked).toEqual([expect.objectContaining({ method: "POST", body: '{"a":1}', headers: expect.objectContaining(business) })]);
  });

  it("passes a photo as it is, up to what the member service takes, and nothing else that large", async () => {
    const { cookie, csrf } = await signIn();
    const upload = (path: string, body: string) => relay(path, { cookie, method: "POST", headers: { ...csrf, "content-type": "image/jpeg", "content-length": `${body.length}` }, body });
    const photos = `member/staff/conversations/${ID}/photos`;
    const photo = "x".repeat(10 * 1024 * 1024);
    expect((await upload(photos, `${photo}x`)).status).toBe(413);
    expect((await upload(`member/staff/conversations/${ID}/messages`, photo)).status).toBe(413);
    expect(services.asked).toEqual([]);
    expect((await upload(photos, photo)).status).toBe(200);
    expect(services.asked[0]?.headers).toMatchObject({ "content-type": "image/jpeg" });
    expect(services.asked[0]?.body.length).toBe(photo.length);
    // Refused for its token, it cannot be sent on once more: the browser is asked to.
    services.answer = (response) => {
      services.answer = null;
      response.writeHead(401).end();
    };
    expect((await upload(photos, "x")).status).toBe(503);
    expect((await upload(photos, "x")).status).toBe(200);
  });

  it("takes one message back, by the console's own page", async () => {
    const { cookie, csrf } = await signIn();
    const message = `member/staff/conversations/${ID}/messages/3`;
    expect((await relay(message, { cookie, method: "DELETE" })).status).toBe(403);
    expect((await relay(message, { cookie, method: "DELETE", headers: csrf })).status).toBe(200);
    expect(services.asked).toEqual([expect.objectContaining({ method: "DELETE", url: `/v1/staff/conversations/${ID}/messages/3` })]);
  });

  it("turns an account away from its next request once it is off", async () => {
    const { cookie } = await signIn();
    expect((await relay(LIST, { cookie })).status).toBe(200);
    issuer.off = true;
    expect((await relay(LIST, { cookie })).status).toBe(401);
    // Gone, not only refused once.
    issuer.off = false;
    expect((await relay(LIST, { cookie })).status).toBe(401);
  });

  it("carries no role taken away, and nothing for somebody with none", async () => {
    issuer.roles = ["Admin", "Operator"];
    const { cookie } = await signIn();
    issuer.roles = ["Operator"];
    await relay(LIST, { cookie });
    expect(services.asked[0]?.headers.authorization).toBe(`Bearer ${issuer.access}`);
    expect((await (await whoami()).json()).roles).toEqual(["Operator"]);
    issuer.roles = [];
    expect((await relay(LIST, { cookie })).status).toBe(403);
    expect((await whoami()).status).toBe(200);
  });

  it("ends no session because the issuer could not answer", async () => {
    issuer.lifetime = 0;
    const { cookie } = await signIn();
    issuer.refusal = [500, "server_error"];
    expect((await relay(LIST, { cookie })).status).toBe(503);
    issuer.refusal = null;
    expect((await relay(LIST, { cookie })).status).toBe(200);
  });

  it("asks once more with a new token when a service refuses the first", async () => {
    const { cookie } = await signIn();
    const first = issuer.access;
    services.answer = (response) => {
      services.answer = null;
      response.writeHead(401).end();
    };
    expect((await relay(LIST, { cookie })).status).toBe(200);
    expect(services.asked.map(({ headers }) => headers.authorization)).toEqual([`Bearer ${first}`, `Bearer ${issuer.access}`]);
    expect(issuer.access).not.toBe(first);
  });

  it("hands back what the service says, and says so when it does not answer", async () => {
    const { cookie } = await signIn();
    services.answer = (response) => response.writeHead(409, { "content-type": "application/problem+json", "set-cookie": "x=1", server: "x" }).end('{"code":"taken"}');
    const refused = await relay(LIST, { cookie });
    expect([refused.status, await refused.json(), Object.fromEntries(refused.headers)]).toEqual([
      409,
      { code: "taken" },
      { "cache-control": "no-store", "content-type": "application/problem+json" },
    ]);
    services.answer = (response) => response.destroy();
    expect((await relay(LIST, { cookie })).status).toBe(502);
  });

  it("lets the service say how long an answer is kept, and by what it is asked again", async () => {
    const { cookie } = await signIn();
    services.answer = (response) => response.writeHead(304, { etag: '"a"', "cache-control": "no-cache" }).end();
    const same = await relay(LIST, { cookie, headers: { "if-none-match": '"a"' } });
    expect([same.status, same.headers.get("etag"), same.headers.get("cache-control")]).toEqual([304, '"a"', "no-cache"]);
    expect(services.asked[0]?.headers["if-none-match"]).toBe('"a"');
  });

  it("looks at the session once a request", async () => {
    const { cookie } = await signIn();
    const sees = vi.spyOn(Pool.prototype, "query");
    expect((await relay(LIST, { cookie })).status).toBe(200);
    expect(sees).toHaveBeenCalledTimes(1);
    sees.mockRestore();
  });

  it("asks once more what has a key when the service closed the connection without an answer", async () => {
    const { cookie, csrf } = await signIn();
    const say = (headers: Record<string, string>) => {
      services.asked = [];
      services.answer = (response) => {
        services.answer = null;
        response.destroy();
      };
      return relay("member/staff/conversations/00000000-0000-5000-8000-000000000001/messages", {
        method: "POST",
        cookie,
        headers: { ...csrf, "content-type": "application/json", ...headers },
        body: '{"text":"x"}',
      });
    };
    expect((await say({ "idempotency-key": "k" })).status).toBe(200);
    expect(services.asked.map(({ headers, body }) => [headers["idempotency-key"], String(body)])).toEqual([
      ["k", '{"text":"x"}'],
      ["k", '{"text":"x"}'],
    ]);
    expect((await say({})).status).toBe(502);
    expect(services.asked).toHaveLength(1);
  });

  it("passes a stream as it comes", async () => {
    const { cookie } = await signIn();
    const closed = new Promise((done) => {
      services.answer = (response) => {
        response.writeHead(200, { "content-type": "text/event-stream" }).write("data: 1\n\n");
        response.on("close", done);
      };
    });
    const answer = await relay("member/staff/conversations", { cookie });
    expect(answer.headers.get("cache-control")).toBe("no-store, no-transform");
    const reader = answer.body?.getReader();
    expect(new TextDecoder().decode((await reader?.read())?.value)).toBe("data: 1\n\n");
    // The service's side ends with the browser's.
    await reader?.cancel();
    await closed;
  });
});

describe("ending sessions", () => {
  it.each([
    "deactivate",
    "password-link",
  ])("signs a person out of every browser after %s, once it is done", async (action) => {
    // The fake issuer keeps one token alone, so the other browser asks only whether it is signed in.
    const other = await signIn();
    const mine = await signIn();
    const signedIn = async ({ cookie }: typeof mine) => {
      later.cookie = cookie.split("=")[1] ?? "";
      return (await whoami()).status;
    };
    const change = () => relay(`identity/staff-accounts/${PERSON}/${action}`, { cookie: mine.cookie, method: "POST", headers: mine.csrf, body: "{}" });
    services.answer = (response) => response.writeHead(409).end();
    expect((await change()).status).toBe(409);
    expect(await signedIn(other)).toBe(200);
    services.answer = null;
    expect((await change()).status).toBe(200);
    for (const browser of [mine, other]) expect(await signedIn(browser)).toBe(401);
  });

  it("signs out here and at the issuer, and both are on record", async () => {
    const { cookie, csrf } = await signIn();
    const token = `Bearer ${issuer.access}`;
    const leave = (headers: Record<string, string>) => logout(ask("/auth/logout", { method: "POST", cookie, headers: { "cf-connecting-ip": ADDRESS, ...headers } }));
    expect((await leave({})).status).toBe(403);
    const out = await leave(csrf);
    expect(out.headers.getSetCookie()).toEqual([expect.stringMatching(/^__Host-session=; .*Max-Age=0/)]);
    expect(await out.json()).toEqual({ end_session_url: null });
    expect(issuer.ended).toEqual([PERSON]);
    expect((await whoami()).status).toBe(401);
    await Promise.all(later.after);
    expect(services.noted).toEqual([
      { event: "sign_in", address: ADDRESS, token },
      { event: "sign_out", address: ADDRESS, token },
    ]);
  });
});
