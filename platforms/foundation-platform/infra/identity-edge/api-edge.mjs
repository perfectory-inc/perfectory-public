// The API platform's public edge (contract api_edge). ROUTES, the route table built from the services' OpenAPI
// documents ({ origin, pattern, methods }), is written into this module by infra/identity-edge api-edge.tf as it uploads
// it: a JSON binding holds at most 5 KB (Workers limits, environment variable size), the script 64 MiB. Its bindings,
// all from api-edge.tf: ACCESS_CLIENT_ID and ACCESS_CLIENT_SECRET, the Access service token every
// service's hostname admits; VISITOR_RATE_LIMIT, the per-visitor allowance; LOAD_TOKEN and LOAD_TOKEN_HEADER, our
// load test's token and the header it comes in (a request carrying it is not counted, as at the by-PNU Workers'
// edge-worker); ALLOWED_ORIGINS, the browser apps that may read it (r2-connections browser_origins, comma-joined);
// VIEWER_ADDRESS_HEADER and VIEWER_ADDRESS_ASN, where the Seoul front door names the visitor (r2-connections
// visitor_rate_limit); SERVER_ADDRESS, the platform's one outbound address (network.egress.address), from which a
// product's API asks for its signed-in members; RETRY_AFTER_SECONDS, the allowance's period, sent with a 429.
// No path is written here.
//
// Each GET's body is kept in this data centre's cache (Cloudflare's Cache API) under the service URL and asked again
// with its ETag every time: the service answers 304 with no body while it is unchanged
// (crates/technical/foundation-http-validators), so AWS sends headers instead of the page, and a new publish is a new
// tag at the next request. Nothing is purged and nothing stale is served.
//
// A member's own routes (the member API) carry their sign-in token: it and a write's body go to the service, and an
// answer to a request that carries a token is never kept, so no one is served another person's page.

const ROUTES = [];

// if-match: a listing write names the version it changes (foundation-listing-api write.rs).
const FORWARDED_HEADERS = ["accept", "if-none-match", "if-match", "authorization", "content-type"];

/** The answer to `request`, asking a service's hostname with `send` (fetch), keeping GET bodies in `store` (a Cache)
 * through `later` (ctx.waitUntil). A browser app of ALLOWED_ORIGINS may read every answer (CORS); another origin's
 * browser is refused before anything is counted or asked. */
export async function answer(request, env, send, store = null, later = () => {}) {
  const origin = request.headers.get("origin");
  const allowed = (env.ALLOWED_ORIGINS ?? "").split(",").filter(Boolean);
  if (origin !== null && !allowed.includes(origin)) return problem(403, "Forbidden", "This origin may not read the API.");
  const response = await served(request, env, send, store, later);
  if (origin === null) return response;
  const shared = new Response(response.body, response);
  shared.headers.set("access-control-allow-origin", origin);
  shared.headers.append("vary", "Origin");
  shared.headers.set("access-control-expose-headers", "etag, location");
  return shared;
}

async function served(request, env, send, store, later) {
  const url = new URL(request.url);
  // A path may match more than one operation's pattern (/v1/listings/{id} and /v1/listings/{id}:submit): the one
  // that takes the method answers.
  const matching = env.ROUTES.filter((r) => new RegExp(r.pattern).test(url.pathname));
  if (!matching.length) return problem(404, "Not Found", "No API serves this path.");
  const allow = [...new Set(matching.flatMap((r) => r.methods))].sort().join(", ");
  // A browser's preflight: the methods this path takes and the headers the edge passes on, answered here.
  if (request.method === "OPTIONS") {
    return new Response(null, {
      status: 204,
      headers: {
        allow,
        "access-control-allow-methods": allow,
        "access-control-allow-headers": FORWARDED_HEADERS.join(", "),
        "access-control-max-age": "86400",
      },
    });
  }
  const route = matching.find((r) => r.methods.includes(request.method));
  if (!route) return problem(405, "Method Not Allowed", `This path takes ${allow}.`, { allow });
  if (!(await loadTest(request, env))) {
    const { success } = await env.VISITOR_RATE_LIMIT.limit({ key: await allowanceKey(request, env) });
    if (!success) {
      return problem(429, "Too Many Requests", "This address has asked too often; wait a few seconds.", {
        "retry-after": env.RETRY_AFTER_SECONDS ?? "10",
      });
    }
  }

  const headers = new Headers({
    "cf-access-client-id": env.ACCESS_CLIENT_ID,
    "cf-access-client-secret": env.ACCESS_CLIENT_SECRET,
  });
  for (const name of FORWARDED_HEADERS) {
    const value = request.headers.get(name);
    if (value) headers.set(name, value);
  }
  const target = `https://${route.origin}${url.pathname}${url.search}`;
  const shared = request.method === "GET" && !request.headers.has("authorization") ? store : null;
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
    // The service's own redirect (places:lookup's 303) stays, pointed at the edge's host.
    const target = new URL(upstream.headers.get("location") ?? "", `https://${route.origin}`);
    if (target.host !== route.origin) return problem(502, "Bad Gateway", "The service did not admit the edge.");
    response.headers.set("location", `${target.pathname}${target.search}`);
  }
  response.headers.delete("set-cookie");
  return response;
}

/** Whose allowance `request` counts on: the member whose token our own server passes on (many members, one address),
 * else the visitor's address. A token from anywhere else is only what its sender wrote, and so earns no allowance. */
async function allowanceKey(request, env) {
  const address = visitorAddress(request, env);
  const token = request.headers.get("authorization");
  if (token === null || address !== env.SERVER_ADDRESS) return address;
  const digest = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(token));
  return `member:${Array.from(new Uint8Array(digest), (byte) => byte.toString(16).padStart(2, "0")).join("")}`;
}

/** The visitor's address: the one CloudFront names (ip:port) when the request came from Amazon's network
 * (request.cf.asn, which Cloudflare sets and no client can), else the address that connected; behind the front door
 * every request connects from CloudFront (edge-worker visitorAddress). */
function visitorAddress(request, env) {
  const viewer = env.VIEWER_ADDRESS_HEADER ? request.headers.get(env.VIEWER_ADDRESS_HEADER) : null;
  if (viewer !== null && String(request.cf?.asn) === env.VIEWER_ADDRESS_ASN) {
    const address = viewer.slice(0, Math.max(0, viewer.lastIndexOf(":")));
    if (/^[0-9a-fA-F:.]+$/.test(address)) return address;
  }
  return request.headers.get("cf-connecting-ip") ?? "unknown";
}

/** Whether `request` carries our load test's token. Both sides are hashed so the comparison runs over equal lengths
 * whatever was sent, every byte compared (edge-worker sameToken). */
async function loadTest(request, env) {
  const sent = env.LOAD_TOKEN_HEADER ? request.headers.get(env.LOAD_TOKEN_HEADER) : null;
  if (sent === null || typeof env.LOAD_TOKEN !== "string" || env.LOAD_TOKEN === "") return false;
  const encoder = new TextEncoder();
  const [a, b] = await Promise.all([sent, env.LOAD_TOKEN].map((text) => crypto.subtle.digest("SHA-256", encoder.encode(text))));
  const [left, right] = [new Uint8Array(a), new Uint8Array(b)];
  let difference = 0;
  for (let index = 0; index < left.length; index += 1) difference |= left[index] ^ right[index];
  return difference === 0;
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

function problem(status, title, detail, headers = {}) {
  return Response.json({ type: "about:blank", title, status, detail }, {
    status,
    headers: { ...headers, "content-type": "application/problem+json", "cache-control": "no-store" },
  });
}

export default {
  fetch: (request, env, ctx) => answer(request, { ...env, ROUTES }, fetch, caches.default, (promise) => ctx.waitUntil(promise)),
};
