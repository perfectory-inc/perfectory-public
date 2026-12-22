import assert from "node:assert/strict";
import { test } from "node:test";
import { answer } from "./api-edge.mjs";

const env = (allowed = true) => ({
  ROUTES: [
    { origin: "listing.example.test", pattern: "^/v1/listings$", methods: ["GET"] },
    { origin: "listing.example.test", pattern: "^/v1/listings/[^/]+$", methods: ["GET", "PUT"] },
    { origin: "listing.example.test", pattern: "^/v1/listings/[^/]+:submit$", methods: ["POST"] },
    { origin: "member.example.test", pattern: "^/v1/members/me/interests$", methods: ["GET"] },
    { origin: "member.example.test", pattern: "^/v1/members/me/consents$", methods: ["POST"] },
  ],
  ACCESS_CLIENT_ID: "id",
  ACCESS_CLIENT_SECRET: "secret",
  VISITOR_RATE_LIMIT: { limit: async () => ({ success: allowed }) },
});

const asked = [];
const send = async (request) => {
  asked.push(request);
  return new Response("{}", { status: 200, headers: { "set-cookie": "CF_Authorization=x", etag: '"1"' } });
};

test("a declared route goes to its service with the token, and the cookie stays behind", async () => {
  asked.length = 0;
  const response = await answer(
    new Request("https://api.example.test/v1/listings/abc?x=1", { headers: { accept: "application/json", cookie: "a=b" } }),
    env(),
    send,
  );
  assert.equal(response.status, 200);
  assert.equal(response.headers.get("set-cookie"), null);
  assert.equal(response.headers.get("etag"), '"1"');
  const [upstream] = asked;
  assert.equal(upstream.url, "https://listing.example.test/v1/listings/abc?x=1");
  assert.equal(upstream.headers.get("cf-access-client-id"), "id");
  assert.equal(upstream.headers.get("cf-access-client-secret"), "secret");
  assert.equal(upstream.headers.get("accept"), "application/json");
  assert.equal(upstream.headers.get("cookie"), null);
});

test("an undeclared path, method or an exhausted allowance never reaches a service", async () => {
  asked.length = 0;
  assert.equal((await answer(new Request("https://api.example.test/v1/listings/a/b"), env(), send)).status, 404);
  assert.equal((await answer(new Request("https://api.example.test/v2/listings"), env(), send)).status, 404);
  const post = await answer(new Request("https://api.example.test/v1/listings", { method: "POST" }), env(), send);
  assert.equal(post.status, 405);
  assert.equal(post.headers.get("allow"), "GET");
  assert.equal(post.headers.get("content-type"), "application/problem+json");
  assert.equal((await post.json()).status, 405);
  const spent = await answer(new Request("https://api.example.test/v1/listings"), { ...env(false), RETRY_AFTER_SECONDS: "10" }, send);
  assert.equal(spent.status, 429);
  assert.equal(spent.headers.get("retry-after"), "10");
  assert.equal(asked.length, 0);
});

test("our load test's token skips the allowance, a wrong one is counted, and neither reaches the service", async () => {
  asked.length = 0;
  const loaded = { ...env(false), LOAD_TOKEN: "load-secret", LOAD_TOKEN_HEADER: "Foundation-Load-Token" };
  const ask = (token) => answer(new Request("https://api.example.test/v1/listings", { headers: { "foundation-load-token": token } }), loaded, send);
  assert.equal((await ask("load-secret")).status, 200);
  assert.equal((await ask("load-secreT")).status, 429);
  assert.equal((await answer(new Request("https://api.example.test/v1/listings"), loaded, send)).status, 429);
  assert.equal(asked.length, 1);
  assert.equal(asked[0].headers.get("foundation-load-token"), null);
  // A Worker without its token counts every request, the header or not.
  const tokenless = { ...env(false), LOAD_TOKEN_HEADER: "Foundation-Load-Token" };
  const sent = new Request("https://api.example.test/v1/listings", { headers: { "foundation-load-token": "" } });
  assert.equal((await answer(sent, tokenless, send)).status, 429);
});

test("Access refusing the token is a 502, not its login redirect", async () => {
  const refused = async () =>
    new Response(null, { status: 302, headers: { location: "https://team.cloudflareaccess.com/cdn-cgi/access/login/x" } });
  const response = await answer(new Request("https://api.example.test/v1/listings"), env(), refused);
  assert.equal(response.status, 502);
  assert.equal(response.headers.get("location"), null);
});

test("the service's own redirect reaches the caller, pointed at the edge (places:lookup 303/301)", async () => {
  for (const [status, location, edge] of [
    [303, "/v1/listings/abc", "/v1/listings/abc"],
    [301, "https://listing.example.test/v1/listings/abc?x=1", "/v1/listings/abc?x=1"],
  ]) {
    const moved = async () => new Response(null, { status, headers: { location, "set-cookie": "CF_Authorization=x" } });
    const response = await answer(new Request("https://api.example.test/v1/listings"), env(), moved);
    assert.equal(response.status, status);
    assert.equal(response.headers.get("location"), edge);
    assert.equal(response.headers.get("set-cookie"), null);
  }
});

test("a kept body is asked again with its tag: unchanged costs the service no body, a new publish is a new page", async () => {
  const kept = new Map();
  const store = {
    match: async (url) => kept.get(url)?.clone(),
    put: async (url, response) => void kept.set(url, response),
  };
  const pending = [];
  const later = (promise) => pending.push(promise);
  let page = { tag: '"v1"', body: '{"listings":[1]}' };
  const seen = [];
  const service = async (request) => {
    seen.push(request.headers.get("if-none-match"));
    if (request.headers.get("if-none-match") === page.tag) {
      return new Response(null, { status: 304, headers: { etag: page.tag, "set-cookie": "CF_Authorization=x" } });
    }
    return new Response(page.body, { status: 200, headers: { etag: page.tag, "cache-control": "no-cache", "set-cookie": "CF_Authorization=x" } });
  };
  const get = (headers = {}) =>
    answer(new Request("https://api.example.test/v1/listings?limit=5", { headers }), env(), service, store, later);

  const first = await get();
  await Promise.all(pending);
  assert.equal(await first.text(), '{"listings":[1]}');
  assert.equal(first.headers.get("set-cookie"), null);
  assert.equal(kept.get("https://listing.example.test/v1/listings?limit=5").headers.get("cache-control"), "max-age=86400");

  const second = await get();
  assert.equal(seen.at(-1), '"v1"');
  assert.equal(second.status, 200);
  assert.equal(await second.text(), '{"listings":[1]}');
  assert.equal(second.headers.get("cache-control"), "no-cache");

  const held = await get({ "if-none-match": '"v1"' });
  assert.equal(held.status, 304);

  page = { tag: '"v2"', body: '{"listings":[1,2]}' };
  const published = await get();
  assert.equal(published.status, 200);
  assert.equal(await published.text(), '{"listings":[1,2]}');
});

test("a tile answered to a member is kept for no one: the next visitor gets the public one", async () => {
  const kept = new Map();
  const store = { match: async (url) => kept.get(url)?.clone(), put: async (url, response) => void kept.set(url, response) };
  const pending = [];
  const service = async (request) => {
    const own = request.headers.has("authorization");
    if (!own && request.headers.get("if-none-match") === '"public"') return new Response(null, { status: 304 });
    return new Response(own ? "with quiet lots" : "public", {
      status: 200,
      headers: { etag: own ? '"own"' : '"public"', "cache-control": own ? "private, no-store" : "no-cache" },
    });
  };
  const get = async (headers = {}) => {
    const request = new Request("https://api.example.test/v1/listings/tiles/6/54/25", { headers });
    const routes = { ...env(), ROUTES: [{ origin: "listing.example.test", pattern: "^/v1/listings/tiles/[^/]+/[^/]+/[^/]+$", methods: ["GET"] }] };
    const response = await answer(request, routes, service, store, (promise) => pending.push(promise));
    await Promise.all(pending);
    return response;
  };
  const member = { authorization: "Bearer member" };
  const own = await get(member);
  assert.equal(await own.text(), "with quiet lots");
  assert.equal(own.headers.get("cache-control"), "private, no-store");
  assert.equal(kept.size, 0);
  assert.equal(await (await get()).text(), "public");
  assert.equal(await (await get(member)).text(), "with quiet lots");
  assert.equal(await (await get()).text(), "public");
});

test("an error is never kept", async () => {
  const kept = new Map();
  const store = { match: async (url) => kept.get(url), put: async (url, response) => void kept.set(url, response) };
  const failing = async () => new Response("down", { status: 503, headers: { "cache-control": "no-store" } });
  const response = await answer(new Request("https://api.example.test/v1/listings"), env(), failing, store);
  assert.equal(response.status, 503);
  assert.equal(kept.size, 0);
});

test("a member's token and a write's body reach the service, and an answer to a token is never kept", async () => {
  const kept = new Map();
  const store = { match: async (url) => kept.get(url), put: async (url, response) => void kept.set(url, response) };
  const seen = [];
  const service = async (request) => {
    seen.push({ token: request.headers.get("authorization"), type: request.headers.get("content-type"), body: await request.text() });
    return new Response("[]", { status: 200, headers: { etag: '"me"' } });
  };
  const mine = await answer(
    new Request("https://api.example.test/v1/members/me/interests", { headers: { authorization: "Bearer member" } }),
    env(),
    service,
    store,
  );
  assert.equal(mine.status, 200);
  assert.equal(kept.size, 0);
  const sent = await answer(
    new Request("https://api.example.test/v1/members/me/consents", {
      method: "POST",
      headers: { authorization: "Bearer member", "content-type": "application/json" },
      body: '{"given":true}',
    }),
    env(),
    service,
    store,
  );
  assert.equal(sent.status, 200);
  assert.deepEqual(seen, [
    { token: "Bearer member", type: null, body: "" },
    { token: "Bearer member", type: "application/json", body: '{"given":true}' },
  ]);
  assert.equal(kept.size, 0);
});

test("a transition reaches the operation that takes its method, with the version it changes", async () => {
  asked.length = 0;
  const submit = await answer(
    new Request("https://api.example.test/v1/listings/abc:submit", {
      method: "POST",
      headers: { authorization: "Bearer member", "if-match": '"3"' },
    }),
    env(),
    send,
  );
  assert.equal(submit.status, 200);
  assert.equal(asked[0].url, "https://listing.example.test/v1/listings/abc:submit");
  assert.equal(asked[0].headers.get("if-match"), '"3"');
  const del = await answer(new Request("https://api.example.test/v1/listings/abc:submit", { method: "DELETE" }), env(), send);
  assert.equal(del.status, 405);
  assert.equal(del.headers.get("allow"), "GET, POST, PUT");
});

test("a browser app of the list reads the answer and its preflight is answered here; another origin is refused", async () => {
  asked.length = 0;
  const browser = { ...env(), ALLOWED_ORIGINS: "https://app.example.test,http://localhost:3000" };
  const read = await answer(
    new Request("https://api.example.test/v1/listings", { headers: { origin: "https://app.example.test" } }),
    browser,
    send,
  );
  assert.equal(read.status, 200);
  assert.equal(read.headers.get("access-control-allow-origin"), "https://app.example.test");
  assert.match(read.headers.get("vary"), /Origin/);
  const preflight = await answer(
    new Request("https://api.example.test/v1/listings/abc", { method: "OPTIONS", headers: { origin: "http://localhost:3000" } }),
    browser,
    send,
  );
  assert.equal(preflight.status, 204);
  assert.equal(preflight.headers.get("access-control-allow-origin"), "http://localhost:3000");
  assert.equal(preflight.headers.get("access-control-allow-methods"), "GET, PUT");
  assert.match(preflight.headers.get("access-control-allow-headers"), /if-match/);
  const stranger = await answer(
    new Request("https://api.example.test/v1/listings", { headers: { origin: "https://evil.example.test" } }),
    browser,
    send,
  );
  assert.equal(stranger.status, 403);
  assert.equal(asked.length, 1);
});

test("behind the front door the allowance is the visitor's, named by CloudFront only on Amazon's network", async () => {
  const keys = [];
  const counted = {
    ...env(),
    VISITOR_RATE_LIMIT: { limit: async ({ key }) => (keys.push(key), { success: true }) },
    VIEWER_ADDRESS_HEADER: "CloudFront-Viewer-Address",
    VIEWER_ADDRESS_ASN: "16509",
  };
  const ask = async (asn, viewer) => {
    const request = new Request("https://api-origin.example.test/v1/listings", {
      headers: { "cloudfront-viewer-address": viewer, "cf-connecting-ip": "198.51.100.9" },
    });
    Object.defineProperty(request, "cf", { value: { asn } });
    await answer(request, counted, send);
  };
  await ask(16509, "192.0.2.7:51234");
  await ask(16509, "2001:db8::5:443");
  await ask(16509, "not an address:1");
  await ask(64500, "192.0.2.7:51234");
  assert.deepEqual(keys, ["192.0.2.7", "2001:db8::5", "198.51.100.9", "198.51.100.9"]);
});

test("our own server's request counts on the member whose token it passes on, anyone else's on their address", async () => {
  const keys = [];
  const counted = {
    ...env(),
    VISITOR_RATE_LIMIT: { limit: async ({ key }) => (keys.push(key), { success: true }) },
    SERVER_ADDRESS: "198.51.100.9",
  };
  const ask = (address, token) =>
    answer(
      new Request("https://api.example.test/v1/listings", {
        headers: { "cf-connecting-ip": address, ...(token ? { authorization: `Bearer ${token}` } : {}) },
      }),
      counted,
      send,
    );
  await ask("198.51.100.9", "one");
  await ask("198.51.100.9", "two");
  await ask("198.51.100.9", "one");
  await ask("198.51.100.9");
  await ask("192.0.2.7", "one");
  assert.match(keys[0], /^member:[0-9a-f]{64}$/);
  assert.notEqual(keys[0], keys[1]);
  assert.equal(keys[0], keys[2]);
  assert.deepEqual(keys.slice(3), ["198.51.100.9", "192.0.2.7"]);
});
