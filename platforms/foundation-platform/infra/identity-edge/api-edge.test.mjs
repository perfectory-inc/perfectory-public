import assert from "node:assert/strict";
import { test } from "node:test";
import { answer } from "./api-edge.mjs";

const env = (allowed = true) => ({
  ROUTES: [
    { origin: "listing.example.test", pattern: "^/v1/listings$", methods: ["GET"] },
    { origin: "listing.example.test", pattern: "^/v1/listings/[^/]+$", methods: ["GET"] },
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
