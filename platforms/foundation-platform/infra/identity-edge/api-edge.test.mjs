import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { answer } from "./api-edge.mjs";

const env = (allowed = true) => ({
  ROUTES: [
    { origin: "listing.example.test", pattern: "^/v1/listings$", methods: ["GET"] },
    { origin: "listing.example.test", pattern: "^/v1/listings/[^/]+$", methods: ["GET", "PUT"] },
    { origin: "listing.example.test", pattern: "^/v1/listings/[^/]+:submit$", methods: ["POST"] },
    { origin: "member.example.test", pattern: "^/v1/me/interests$", methods: ["GET"] },
    { origin: "member.example.test", pattern: "^/v1/me/consents$", methods: ["POST"] },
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

test("nobody outside can ask for the edition that is not in service yet", async () => {
  const definition = new URL("../../jobs/platform.definition.json", import.meta.url);
  const { artifacts } = JSON.parse(readFileSync(definition, "utf8"));
  const connections = artifacts["platforms/foundation-platform/config/r2-connections.contract.json"];
  const coming = connections.serving_edition.next_header;
  asked.length = 0;
  await answer(new Request("https://api.example.test/v1/listings", { headers: { [coming]: "any" } }), env(), send);
  assert.equal(asked.length, 1);
  assert.equal(asked[0].headers.get(coming), null);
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

test("an answer its reader alone may keep is not kept here and passes as the service gave it", async () => {
  const kept = new Map();
  const store = { match: async (url) => kept.get(url), put: async (url, response) => void kept.set(url, response) };
  const service = async (request) =>
    request.headers.get("if-none-match") === '"v1"'
      ? new Response(null, { status: 304, headers: { etag: '"v1"', "cache-control": "private, max-age=60", "x-edition": "second" } })
      : new Response("{}", { status: 200, headers: { etag: '"v1"', "cache-control": "private, max-age=60", "x-edition": "first" } });
  const get = (headers = {}) => answer(new Request("https://api.example.test/v1/listings", { headers }), env(), service, store);

  const first = await get();
  assert.equal(first.headers.get("cache-control"), "private, max-age=60");
  assert.equal(kept.size, 0);

  const again = await get({ "if-none-match": '"v1"' });
  assert.equal(again.status, 304);
  assert.equal(again.headers.get("x-edition"), "second");
});

test("a map's tile passes as the service packed it, for the front door to keep, and an empty one has no body", async () => {
  const forEver = "public, max-age=31536000, immutable";
  const headers = { "cache-control": forEver, "content-type": "application/x-protobuf", "content-encoding": "gzip" };
  const store = { match: async () => undefined, put: async () => assert.fail("a tile has no tag to ask by") };
  const ask = (tile) => answer(new Request("https://api.example.test/v1/listings/1", { headers: { origin: "https://web.example.test" } }),
    { ...env(), ALLOWED_ORIGINS: "https://web.example.test" }, async () => tile, store);
  const tile = await ask(new Response(new Uint8Array([31, 139]), { headers }));
  assert.equal(tile.status, 200);
  for (const [name, value] of Object.entries(headers)) assert.equal(tile.headers.get(name), value);
  assert.equal(tile.headers.get("access-control-allow-origin"), "https://web.example.test");
  assert.deepEqual([...new Uint8Array(await tile.arrayBuffer())], [31, 139]);
  const empty = await ask(new Response(null, { status: 204, headers: { "cache-control": forEver } }));
  assert.equal(empty.status, 204);
  assert.equal(empty.headers.get("cache-control"), forEver);
});

test("an answer that never changes passes as the service gave it: the caches on its way keep it", async () => {
  const kept = new Map();
  const store = { match: async (url) => kept.get(url), put: async (url, response) => void kept.set(url, response) };
  const forever = "public, max-age=31536000, immutable";
  const service = async () => new Response("{}", { status: 200, headers: { etag: '"v1"', "cache-control": forever } });

  const response = await answer(new Request("https://api.example.test/v1/listings"), env(), service, store);
  assert.equal(response.headers.get("cache-control"), forever);
  assert.equal(kept.size, 0);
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
    new Request("https://api.example.test/v1/me/interests", { headers: { authorization: "Bearer member" } }),
    env(),
    service,
    store,
  );
  assert.equal(mine.status, 200);
  assert.equal(kept.size, 0);
  const sent = await answer(
    new Request("https://api.example.test/v1/me/consents", {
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
      headers: { authorization: "Bearer member", "if-match": '"3"', "x-staff-address": "192.0.2.7", "cf-connecting-ip": "198.51.100.9" },
    }),
    env(),
    send,
  );
  assert.equal(submit.status, 200);
  assert.equal(asked[0].url, "https://listing.example.test/v1/listings/abc:submit");
  assert.equal(asked[0].headers.get("if-match"), '"3"');
  assert.equal(asked[0].headers.get("x-staff-address"), "192.0.2.7, 198.51.100.9", "what was said, then who asked");
  const del = await answer(new Request("https://api.example.test/v1/listings/abc:submit", { method: "DELETE" }), env(), send);
  assert.equal(del.status, 405);
  assert.equal(del.headers.get("allow"), "GET, POST, PUT");
});

test("where a token's caller works from is what they said, when it is an address, and always who asked", async () => {
  const passed = async (headers) => {
    asked.length = 0;
    await answer(new Request("https://api.example.test/v1/listings/abc", { headers: { "cf-connecting-ip": "198.51.100.9", ...headers } }), env(), send);
    return asked[0].headers.get("x-staff-address");
  };
  const authorization = "Bearer staff";
  for (const said of ["\u00ff", "192.0.2.7, 192.0.2.8", "here"]) {
    assert.equal(await passed({ authorization, "x-staff-address": said }), "invalid, 198.51.100.9", said);
  }
  assert.equal(await passed({ authorization }), "198.51.100.9");
  assert.equal(await passed({ "x-staff-address": "192.0.2.7" }), null, "no token, no staff");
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
    VIEWER_IPV6_PREFIX_BITS: "64",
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
  await ask(16509, "2001:0DB8:0000:0000:a1b2:0:0:7:443");
  await ask(16509, "2001:db8:0:1::5:443");
  await ask(16509, "not an address:1");
  await ask(64500, "192.0.2.7:51234");
  assert.deepEqual(keys, ["192.0.2.7", "2001:db8:0:0::/64", "2001:db8:0:0::/64", "2001:db8:0:1::/64", "198.51.100.9", "198.51.100.9"]);
});

// The key ledger (config/api-keys.contract.json): synthetic keys only.
const sha256 = async (text) => Buffer.from(await crypto.subtle.digest("SHA-256", new TextEncoder().encode(text))).toString("hex");
const keyed = async (seen = []) => ({
  ...env(),
  ROUTES: [
    { origin: "member.example.test", pattern: "^/v1/customers$", methods: ["GET"], scopes: { GET: ["customers:read"] } },
    { origin: "data.example.test", pattern: "^/v1/places$", methods: ["GET"], scopes: {} },
  ],
  KEYS: {
    [await sha256("sk-crm")]: { id: "synthetic-crm", gateway_key: "gw-crm", scopes: ["public:read", "customers:read"], recipient: "synthetic-office" },
    [await sha256("sk-partner")]: { id: "synthetic-partner", gateway_key: "gw-partner", scopes: ["public:read"], recipient: null },
  },
  VISITOR_RATE_LIMIT: { limit: async ({ key }) => (seen.push(key), { success: true }) },
});
const get = (path, headers = {}) => new Request(`https://api.example.test${path}`, { headers: { "cf-connecting-ip": "192.0.2.1", ...headers } });
const crm = { "x-api-key": "sk-crm", "x-api-key-id": "gw-crm" };
const partner = { "x-api-key": "sk-partner", "x-api-key-id": "gw-partner" };

test("a scoped operation needs a key that holds its scope, and the service learns only the key's own recipient", async () => {
  asked.length = 0;
  const environment = await keyed();
  assert.equal((await answer(get("/v1/customers"), environment, send)).status, 401);
  assert.equal((await answer(get("/v1/customers", partner), environment, send)).status, 403);
  assert.equal(asked.length, 0);
  const store = { match: async () => assert.fail("a recipient's answer is never shared"), put: async () => assert.fail() };
  const response = await answer(get("/v1/customers", { ...crm, "x-customer-recipient": "forged" }), environment, send, store);
  assert.equal(response.status, 200);
  assert.equal(asked[0].headers.get("x-customer-recipient"), "synthetic-office");
  assert.equal(asked[0].headers.get("x-api-key"), null);
  await answer(get("/v1/places", { ...partner, "x-customer-recipient": "forged" }), environment, send);
  assert.equal(asked[1].headers.get("x-customer-recipient"), null);
});

test("an unknown key, or a real one sent past the gateway that counts it, never passes and counts on its address", async () => {
  asked.length = 0;
  const seen = [];
  const environment = await keyed(seen);
  for (const headers of [{ "x-api-key": "nope" }, { "x-api-key": "" }, { "x-api-key": "sk-partner" }, { ...partner, "x-api-key-id": "gw-crm" }]) {
    assert.equal((await answer(get("/v1/places", headers), environment, send)).status, 401);
  }
  assert.equal(asked.length, 0);
  assert.deepEqual([...new Set(seen)], ["192.0.2.1"]);
});

test("a key's allowance is its own, and an open operation stays open without one", async () => {
  const seen = [];
  const environment = await keyed(seen);
  assert.equal((await answer(get("/v1/places", partner), environment, send)).status, 200);
  assert.equal((await answer(get("/v1/places"), environment, send)).status, 200);
  assert.deepEqual(seen, ["synthetic-partner", "192.0.2.1"]);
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
