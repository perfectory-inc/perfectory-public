// front.js as CloudFront runs it: `import cf from 'cloudfront'` is the runtime's own, so a store stands in for it here.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";

const SOURCE = readFileSync(new URL("front.js", import.meta.url), "utf8");
const TOLD = "const FRONT = { closable: {}, relay: '', origins: [], headers: [] };";
const SITE = "https://site.example";
const FRONT = {
  closable: {
    "listing-api": [[null, "^/v1/listings.*$|^/v1/staff/reports$"]],
    "new-listing": [[["POST"], "^/v1/listings$"]],
    "sign-up": [[["POST"], "^/v1/me$"], [null, "^/api/auth/sign-up/"]],
  },
  relay: "",
  origins: [SITE],
  headers: ["accept", "authorization", "cloudfront-viewer-address"],
};
const WEB = { ...FRONT, relay: "/api/platform", headers: [], closable: { ...FRONT.closable, web: [[null, "^"]] } };

/** The handler of a front told `front`, with `closed` in the store: {name: {why, until}}. */
async function front(front, closed = {}, store = {}) {
  assert.equal(SOURCE.split(TOLD).length, 2);
  const key = `store${Math.random()}`;
  globalThis[key] = {
    kvs: () => ({
      exists: async (name) => name in closed,
      get: async (name, { format }) => (format === "json" ? closed[name] : JSON.stringify(closed[name])),
      ...store,
    }),
  };
  const code = SOURCE.replace("import cf from 'cloudfront';", `const cf = globalThis["${key}"];`).replace(TOLD, `const FRONT = ${JSON.stringify(front)};`);
  const { handler } = await import(`data:text/javascript,${encodeURIComponent(`${code}\nexport { handler };`)}`);
  return (method, uri, headers = {}) =>
    handler({ request: { method, uri, headers: Object.fromEntries(Object.entries(headers).map(([name, value]) => [name, { value }])) } });
}

const LATER = new Date(Date.now() + 3600_000).toISOString();
const SHUT = { why: "매물 올리기를 고치고 있습니다.", until: LATER };
const went = (answer) => answer.statusCode === undefined;

test("an open front hands everything on", async () => {
  const ask = await front(FRONT);
  for (const [method, uri] of [["GET", "/v1/listings"], ["POST", "/v1/listings"], ["POST", "/v1/me"]]) assert.ok(went(await ask(method, uri)));
});

test("a closed act is closed alone: reading and everything else go on", async () => {
  const ask = await front(FRONT, { "new-listing": SHUT });
  const answer = await ask("POST", "/v1/listings");
  assert.equal(answer.statusCode, 503);
  const said = JSON.parse(answer.body.data);
  assert.equal(said.code, "closed");
  assert.match(said.title, /^매물 올리기를 고치고 있습니다\. 다시 여는 때: \d+월 \d+일 \d+:\d\d$/);
  assert.equal(said.detail, said.title);
  const again = Number(answer.headers["retry-after"].value);
  assert.ok(again > 3500 && again <= 3600, String(again));
  assert.equal(answer.headers["cache-control"].value, "no-store");
  for (const [method, uri] of [["GET", "/v1/listings"], ["PUT", "/v1/listings/1"], ["POST", "/v1/me"]]) assert.ok(went(await ask(method, uri)), uri);
});

test("a closed service answers none of its paths", async () => {
  const ask = await front(FRONT, { "listing-api": SHUT });
  for (const [method, uri] of [["GET", "/v1/listings"], ["PUT", "/v1/listings/1"], ["GET", "/v1/staff/reports"]])
    assert.equal((await ask(method, uri)).statusCode, 503, uri);
  assert.ok(went(await ask("GET", "/v1/me")));
});

test("a web's own way to a service is closed with it", async () => {
  const ask = await front(WEB, { "new-listing": SHUT, "sign-up": SHUT });
  for (const uri of ["/api/platform/v1/listings", "/api/platform/v1/me", "/api/auth/sign-up/identity"]) assert.equal((await ask("POST", uri)).statusCode, 503, uri);
  for (const uri of ["/api/auth/sign-in", "/api/platformed/v1/listings", "/"]) assert.ok(went(await ask("POST", uri)), uri);
});

test("a closed web says it on a page to who opens one", async () => {
  const ask = await front(WEB, { web: { why: "<b>고치는</b> 중 & 곧 엽니다.", until: LATER } });
  const page = await ask("GET", "/map", { accept: "text/html,*/*" });
  assert.equal(page.headers["content-type"].value, "text/html; charset=utf-8");
  assert.ok(page.body.data.includes("&lt;b>고치는&lt;/b> 중 &amp; 곧 엽니다. 다시 여는 때: "));
  assert.equal((await ask("GET", "/map", { accept: "*/*" })).headers["content-type"].value, "application/problem+json");
});

test("a time that is past, or none, is not told", async () => {
  for (const until of ["2020-01-01T00:00:00Z", undefined]) {
    const answer = await (await front(FRONT, { "new-listing": { why: "닫았습니다.", until } }))("POST", "/v1/listings");
    assert.equal(JSON.parse(answer.body.data).title, "닫았습니다.");
    assert.equal(answer.headers["retry-after"], undefined);
  }
});

test("our own sites' browsers may read why, and may ask whether they may ask", async () => {
  const ask = await front(FRONT, { "listing-api": SHUT });
  const allowed = async (origin) => (await ask("GET", "/v1/listings", { origin })).headers["access-control-allow-origin"]?.value;
  assert.equal(await allowed(SITE), SITE);
  assert.equal(await allowed("https://other.example"), undefined);
  assert.ok(went(await ask("OPTIONS", "/v1/listings", { origin: SITE })));
});

test("a store that does not answer closes nothing", async () => {
  const ask = await front(FRONT, {}, { exists: async () => Promise.reject(new Error("down")) });
  assert.ok(went(await ask("POST", "/v1/listings")));
});

test("a service gets the named headers and those no function may take away", async () => {
  const sent = { host: "h", "content-length": "1", "transfer-encoding": "chunked", via: "v", "cdn-loop": "c", accept: "a", authorization: "b", "cloudfront-viewer-address": "198.51.100.7:1" };
  const answer = await (await front(FRONT))("POST", "/v1/listings", { ...sent, "foundation-parcel-edition-next": "x", "x-request-id": "1", "user-agent": "u" });
  assert.deepEqual(Object.keys(answer.headers).sort(), Object.keys(sent).sort());
  const other = await (await front(WEB))("GET", "/", { "x-anything": "1" });
  assert.deepEqual(Object.keys(other.headers), ["x-anything"]);
});
