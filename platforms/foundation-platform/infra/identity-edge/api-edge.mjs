// The API platform's public edge (root ADR-0655 decision 6; contract api_edge). Its bindings, all from
// infra/identity-edge api-edge.tf: ROUTES, the route table built from the services' OpenAPI documents
// ({ origin, pattern, methods }); ACCESS_CLIENT_ID and ACCESS_CLIENT_SECRET, the Access service token every
// service's hostname admits; VISITOR_RATE_LIMIT, the per-visitor allowance. No path is written here.

const FORWARDED_HEADERS = ["accept", "if-none-match"];

/** The answer to `request`, asking a service's hostname with `send` (fetch). */
export async function answer(request, env, send) {
  const url = new URL(request.url);
  const route = env.ROUTES.find((r) => new RegExp(r.pattern).test(url.pathname));
  if (!route) return problem(404, "Not Found", "No API serves this path.");
  if (!route.methods.includes(request.method)) {
    return new Response(null, { status: 405, headers: { allow: route.methods.join(", ") } });
  }
  const visitor = request.headers.get("cf-connecting-ip") ?? "unknown";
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
  const upstream = await send(
    new Request(`https://${route.origin}${url.pathname}${url.search}`, {
      method: request.method,
      headers,
      redirect: "manual",
    }),
  );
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

function problem(status, title, detail) {
  return Response.json({ type: "about:blank", title, status, detail }, {
    status,
    headers: { "content-type": "application/problem+json", "cache-control": "no-store" },
  });
}

export default {
  fetch: (request, env) => answer(request, env, fetch),
};
