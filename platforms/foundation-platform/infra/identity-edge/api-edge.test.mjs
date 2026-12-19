import assert from "node:assert/strict";
import { test } from "node:test";
import { answer } from "./api-edge.mjs";

const env = (allowed = true) => ({
  ROUTES: [
    { origin: "listing.example.test", pattern: "^/v1/listings$", methods: ["GET"] },
    { origin: "listing.example.test", pattern: "^/v1/listings/[^/]+$", methods: ["GET"] },
    { origin: "member.example.test", pattern: "^/v1/members/me/interests$", methods: ["GET"] },
    { origin: "member.example.test", pattern: "^/v1/members/[^/]+/notifications$", methods: ["POST"] },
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
  assert.equal((await answer(new Request("https://api.example.test/v1/listings"), env(false), send)).status, 429);
  assert.equal(asked.length, 0);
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
    new Request("https://api.example.test/v1/members/0193/notifications", {
      method: "POST",
      headers: { authorization: "Bearer service", "content-type": "application/json" },
      body: '{"kind":"listing_approved"}',
    }),
    env(),
    service,
    store,
  );
  assert.equal(sent.status, 200);
  assert.deepEqual(seen, [
    { token: "Bearer member", type: null, body: "" },
    { token: "Bearer service", type: "application/json", body: '{"kind":"listing_approved"}' },
  ]);
  assert.equal(kept.size, 0);
});

// The key ledger (config/api-keys.contract.json): synthetic keys only.
const sha256 = async (text) =>
  [...new Uint8Array(await crypto.subtle.digest("SHA-256", new TextEncoder().encode(text)))]
    .map((byte) => byte.toString(16).padStart(2, "0"))
    .join("");
const keyed = async () => ({
  ...env(),
  ROUTES: [
    { origin: "member.example.test", pattern: "^/v1/customers$", methods: ["GET"], scopes: { GET: ["customers:read"] } },
    { origin: "data.example.test", pattern: "^/v1/places$", methods: ["GET"] },
  ],
  SECRET_KEYS: {
    [await sha256("sk-synthetic-crm")]: { id: "synthetic-crm", scopes: ["public:read", "customers:read"], recipient: "synthetic-office" },
    [await sha256("sk-synthetic-partner")]: { id: "synthetic-partner", scopes: ["public:read"], recipient: null },
  },
  PUBLIC_KEYS: { "pk-synthetic-web": { id: "synthetic-web", scopes: ["public:read"], origins: ["https://web.example.test"] } },
});
const get = (path, headers = {}) => new Request(`https://api.example.test${path}`, { headers });

test("a scoped operation needs a key that holds its scope, and the service learns the key and its recipient", async () => {
  asked.length = 0;
  const environment = await keyed();
  assert.equal((await answer(get("/v1/customers"), environment, send)).status, 401);
  assert.equal((await answer(get("/v1/customers", { "x-api-key": "sk-synthetic-partner" }), environment, send)).status, 403);
  assert.equal(asked.length, 0);
  const store = { match: async () => assert.fail("a recipient's answer is never shared"), put: async () => assert.fail() };
  const response = await answer(get("/v1/customers", { "x-api-key": "sk-synthetic-crm" }), environment, send, store);
  assert.equal(response.status, 200);
  const [upstream] = asked;
  assert.equal(upstream.headers.get("x-perfectory-key"), "synthetic-crm");
  assert.equal(upstream.headers.get("x-customer-recipient"), "synthetic-office");
  assert.equal(upstream.headers.get("x-api-key"), null);
});

test("an unknown key, a public key off its origin, or a forged recipient never pass", async () => {
  asked.length = 0;
  const environment = await keyed();
  assert.equal((await answer(get("/v1/places", { "x-api-key": "nope" }), environment, send)).status, 401);
  assert.equal((await answer(get("/v1/places", { "x-api-key": "__proto__" }), environment, send)).status, 401);
  const elsewhere = { "x-api-key": "pk-synthetic-web", origin: "https://evil.example.test" };
  assert.equal((await answer(get("/v1/places", elsewhere), environment, send)).status, 401);
  assert.equal(asked.length, 0);
  const own = { "x-api-key": "pk-synthetic-web", origin: "https://web.example.test", "x-customer-recipient": "forged" };
  assert.equal((await answer(get("/v1/places", own), environment, send)).status, 200);
  assert.equal(asked[0].headers.get("x-perfectory-key"), "synthetic-web");
  assert.equal(asked[0].headers.get("x-customer-recipient"), null);
  // An open operation stays open without a key, as before the ledger.
  assert.equal((await answer(get("/v1/places"), environment, send)).status, 200);
});

test("a key's allowance is its own, not its address's", async () => {
  const keys = [];
  const environment = { ...(await keyed()), VISITOR_RATE_LIMIT: { limit: async ({ key }) => (keys.push(key), { success: true }) } };
  await answer(get("/v1/places", { "x-api-key": "sk-synthetic-partner", "cf-connecting-ip": "192.0.2.1" }), environment, send);
  await answer(get("/v1/places", { "cf-connecting-ip": "192.0.2.1" }), environment, send);
  assert.deepEqual(keys, ["synthetic-partner", "192.0.2.1"]);
});
