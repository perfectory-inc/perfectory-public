// The API platform's public edge (root ADR-0655 decision 6; contract api_edge). Its bindings, all from
// infra/identity-edge api-edge.tf: ROUTES, the route table built from the services' OpenAPI documents
// ({ origin, pattern, methods }); ACCESS_CLIENT_ID and ACCESS_CLIENT_SECRET, the Access service token every
// service's hostname admits; VISITOR_RATE_LIMIT, the per-visitor allowance; SECRET_KEYS and PUBLIC_KEYS, the key
// ledger's keys (config/api-keys.contract.json). No path is written here.
//
// A key comes in KEY_HEADER. A secret key (a server's, through the API Gateway that counts its quota, infra/aws
// api-keys.tf) is found by its SHA-256, a public key by its value and the request's Origin; an unknown key is a 401.
// This check is the authentication: an API Gateway key is for usage plans only. A route's method that asks scopes
// (its OpenAPI security under the ledger's scheme) needs a key holding them all: 401 without a key, 403 short of one. The
// service is told the key's ledger id and, for a key bound to a recipient (customers:read), that recipient; the
// caller's own headers never reach it (only FORWARDED_HEADERS do).
//
// Each GET's body is kept in this data centre's cache (Cloudflare's Cache API) under the service URL and asked again
// with its ETag every time: the service answers 304 with no body while it is unchanged
// (crates/technical/foundation-http-validators), so AWS sends headers instead of the page, and a new publish is a new
// tag at the next request. Nothing is purged and nothing stale is served.
//
// A member's own routes (the member API) carry their sign-in token: it and a write's body go to the service, and an
// answer to a request that carries a token is never kept, so no one is served another person's page.

const FORWARDED_HEADERS = ["accept", "if-none-match", "authorization", "content-type"];
const KEY_HEADER = "x-api-key";

/** The answer to `request`, asking a service's hostname with `send` (fetch), keeping GET bodies in `store` (a Cache)
 * through `later` (ctx.waitUntil). */
export async function answer(request, env, send, store = null, later = () => {}) {
  const url = new URL(request.url);
  const route = env.ROUTES.find((r) => new RegExp(r.pattern).test(url.pathname));
  if (!route) return problem(404, "Not Found", "No API serves this path.");
  if (!route.methods.includes(request.method)) {
    return new Response(null, { status: 405, headers: { allow: route.methods.join(", ") } });
  }
  const caller = await keyHolder(request, env);
  if (caller === undefined) return problem(401, "Unauthorized", "This key is not one of ours, or not for this origin.");
  const asked = route.scopes?.[request.method];
  if (asked && !caller) return problem(401, "Unauthorized", "This operation needs a key.");
  if (asked && !asked.every((scope) => caller.scopes.includes(scope))) {
    return problem(403, "Forbidden", "This key does not hold the scope this operation needs.");
  }
  // A key has its own allowance: the servers behind API Gateway share its addresses.
  const visitor = caller?.id ?? request.headers.get("cf-connecting-ip") ?? "unknown";
  const { success } = await env.VISITOR_RATE_LIMIT.limit({ key: visitor });
  if (!success) return problem(429, "Too Many Requests", "This address has asked too often; wait a few seconds.");

  const headers = new Headers({
    "cf-access-client-id": env.ACCESS_CLIENT_ID,
    "cf-access-client-secret": env.ACCESS_CLIENT_SECRET,
  });
  for (const name of FORWARDED_HEADERS) {
    const value = request.headers.get(name);
    if (value) headers.set(name, value);
  }
  if (caller) headers.set("x-perfectory-key", caller.id);
  if (caller?.recipient) headers.set("x-customer-recipient", caller.recipient);
  const target = `https://${route.origin}${url.pathname}${url.search}`;
  // An answer for one recipient is that recipient's alone.
  const shared = request.method === "GET" && !request.headers.has("authorization") && !caller?.recipient ? store : null;
  const kept = shared ? await shared.match(target) : undefined;
  if (kept?.headers.get("etag")) headers.set("if-none-match", kept.headers.get("etag"));
  // Read whole: a write's body is a small JSON document, and a buffer needs no streaming (duplex) mode.
  const body = ["GET", "HEAD"].includes(request.method) ? undefined : await request.arrayBuffer();
  const upstream = await send(new Request(target, { method: request.method, headers, body, redirect: "manual" }));
  if (upstream.status === 304 && kept) return conditional(request, kept);
  if (upstream.status === 200 && shared && upstream.headers.get("etag")) {
    const response = new Response(upstream.body, upstream);
    response.headers.delete("set-cookie");
    // Kept a day; every use asks the service again first, so the day only bounds the cache's size.
    const copy = new Response(response.clone().body, response);
    copy.headers.set("cache-control", "max-age=86400");
    later(shared.put(target, copy));
    return conditional(request, response);
  }
  const response = new Response(upstream.body, upstream);
  if (upstream.status >= 300 && upstream.status < 400) {
    // Access refusing the token redirects to its login page on another host: never handed to the caller.
    // The service's own redirect (places:lookup's 303/301) stays, pointed at the edge's host.
    const target = new URL(upstream.headers.get("location") ?? "", `https://${route.origin}`);
    if (target.host !== route.origin) return problem(502, "Bad Gateway", "The service did not admit the edge.");
    response.headers.set("location", `${target.pathname}${target.search}`);
  }
  response.headers.delete("set-cookie");
  return response;
}

/** The ledger's key `request` carries: null with none, undefined when it is no active key of ours for its origin. */
async function keyHolder(request, env) {
  const key = request.headers.get(KEY_HEADER);
  if (!key) return null;
  const digest = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(key));
  const hash = [...new Uint8Array(digest)].map((byte) => byte.toString(16).padStart(2, "0")).join("");
  const secret = env.SECRET_KEYS ?? {};
  if (Object.hasOwn(secret, hash)) return secret[hash];
  const open = env.PUBLIC_KEYS ?? {};
  if (Object.hasOwn(open, key) && open[key].origins.includes(request.headers.get("origin") ?? "")) return open[key];
  return undefined;
}

/** `response`, or a bodiless 304 when the caller already holds its tag. */
function conditional(request, response) {
  const tag = response.headers.get("etag");
  const held = (request.headers.get("if-none-match") ?? "").split(",").map((one) => one.trim().replace(/^W\//, ""));
  const fresh = new Response(response.body, response);
  fresh.headers.set("cache-control", "no-cache");
  fresh.headers.delete("set-cookie");
  if (tag && held.includes(tag.replace(/^W\//, ""))) return new Response(null, { status: 304, headers: fresh.headers });
  return fresh;
}

function problem(status, title, detail) {
  return Response.json({ type: "about:blank", title, status, detail }, {
    status,
    headers: { "content-type": "application/problem+json", "cache-control": "no-store" },
  });
}

export default {
  fetch: (request, env, ctx) => answer(request, env, fetch, caches.default, (promise) => ctx.waitUntil(promise)),
};
