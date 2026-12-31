import assert from "node:assert/strict";
import test from "node:test";
import { answer } from "./login-edge.mjs";

const HEADER = "CloudFront-Viewer-Address";

/** Asks `path` once: the key it was counted by (null: not counted), the answer's status, and whether it went on as it came. */
async function ask(path, { asn = 16509, viewer = "192.0.2.7:4711", full = false, until = "0", now = 1000, method = "GET" } = {}) {
  let counted = null;
  let passed = null;
  const env = {
    UNCOUNTED_PATHS: "/.well-known/,/ui/v2/login/_next/",
    VIEWER_ADDRESS_HEADER: HEADER,
    VIEWER_ADDRESS_ASN: "16509",
    VIEWER_IPV6_PREFIX_BITS: "64",
    LOAD_ADDRESS: "198.51.100.9",
    LOAD_UNTIL: until,
    RETRY_AFTER_SECONDS: "10",
    VISITOR_RATE_LIMIT: { limit: async ({ key }) => ((counted = key), { success: !full }) },
  };
  const headers = { "cf-connecting-ip": "203.0.113.5" };
  if (viewer) headers[HEADER] = viewer;
  const request = new Request(`https://accounts.example.invalid${path}`, { method, headers });
  Object.defineProperty(request, "cf", { value: { asn } });
  const response = await answer(request, env, async (sent) => ((passed = sent), new Response("page")), now);
  return { counted, status: response.status, asIs: passed === request, headers: response.headers };
}

test("a visitor behind the front is counted by the address the front names, and the request goes on as it came", async () => {
  const seen = await ask("/oauth/v2/token", { method: "POST" });
  assert.deepEqual([seen.counted, seen.status, seen.asIs], ["192.0.2.7", 200, true]);
});

test("the addresses of one IPv6 subscriber share a count", async () => {
  for (const [address, key] of [
    ["2001:db8:1:2::7", "2001:db8:1:2::/64"], ["2001:DB8:1:2:ffff:0:0:9", "2001:db8:1:2::/64"], ["2001:db8:0001:3::7", "2001:db8:1:3::/64"],
    ["2001:db8::7", "2001:db8:0:0::/64"], ["::1", "0:0:0:0::/64"],
  ]) assert.equal((await ask("/ui/v2/login", { viewer: `${address}:4711` })).counted, key, address);
});

test("an address written by anyone but the front is not believed", async () => {
  assert.equal((await ask("/oauth/v2/token", { asn: 4766 })).counted, "203.0.113.5");
  assert.equal((await ask("/oauth/v2/token", { viewer: "someone:1" })).counted, "203.0.113.5");
  assert.equal((await ask("/oauth/v2/token", { viewer: null })).counted, "203.0.113.5");
});

test("past the allowance nothing reaches the sign-in service", async () => {
  const seen = await ask("/ui/v2/login/password", { full: true });
  assert.deepEqual([seen.status, seen.asIs, seen.headers.get("retry-after"), seen.headers.get("cache-control")], [429, false, "10", "no-store"]);
});

test("discovery and the page's own files are not counted, and no path reaches past them", async () => {
  assert.equal((await ask("/.well-known/openid-configuration")).counted, null);
  assert.equal((await ask("/ui/v2/login/_next/static/a.js")).counted, null);
  for (const path of ["/.well-known/../oauth/v2/token", "/.well-known/%2e%2e/oauth/v2/token"])
    assert.equal((await ask(path)).counted, "192.0.2.7", path);
});

test("the load test's address is not counted, and only until its time", async () => {
  const load = { viewer: "198.51.100.9:80", until: "2000" };
  assert.equal((await ask("/oauth/v2/token", load)).counted, null);
  assert.equal((await ask("/oauth/v2/token", { ...load, now: 2000 })).counted, "198.51.100.9");
  assert.equal((await ask("/oauth/v2/token", { ...load, until: "0" })).counted, "198.51.100.9");
});
