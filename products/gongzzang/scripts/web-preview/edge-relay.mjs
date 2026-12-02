// The preview's origin is not on the public edges' CORS allowlists, and widening those production
// lists is exactly what the preview must not do. So the browser asks this Worker same-origin and
// the Worker asks the edge without an Origin header, the way any server does.
//
// The hostnames are the `public_hostname`s of platforms/foundation-platform/config/
// r2-connections.contract.json, or the door's `origin_hostname` where the Seoul front door
// (config/cdn-front-door.contract.json, root ADR-0461) stands before one: this Worker already
// runs on Cloudflare, so it asks the edge Worker there instead of going out to CloudFront and back.
// edge-relay.test.mjs fails when they drift.
export const EDGES = {
  tiles: "tiles-origin.perfectory.io",
  parcels: "catalog-origin.perfectory.io",
  buildings: "buildings.perfectory.io",
  "unit-prices": "unit-prices.perfectory.io",
  "map-edits": "map-edits.perfectory.io",
};

// The one write relayed: the real-user beacon (root ADR-0255, the contract's
// `map_edit_gateway.real_user_metrics.path`). The gateway would read this Worker's colo as the
// country, so the browser's own goes along by name, through the service binding `binding` to the
// gateway's RumRelay entrypoint: the gateway believes that header nowhere else, since on its
// public hostname anyone could send it (W125 NV-4).
export const RUM = {
  edge: "map-edits",
  path: "/rum",
  countryHeader: "x-rum-viewer-country",
  binding: "MAP_EDITS_RUM",
  entrypoint: "RumRelay",
};

// The preview's one public name: the Seoul front door's web_preview door (cdn-front-door.contract.json).
// CloudFront adds X-Amz-Cf-Id to every request it sends its origin, so a request without it came to
// the workers.dev name directly: an old link, which since 2026-11-09 serves a page built for the
// door and fails its panel reads cross-origin. It is sent to the same path on the door instead.
export const FRONT_DOOR = "web-preview.perfectory.io";

/** The redirect to the front door for a request that did not come through it, else null. */
export function frontDoorRedirect(request) {
  if (request.headers.has("x-amz-cf-id")) return null;
  const url = new URL(request.url);
  // 308 keeps a POST (the real-user beacon) a POST; 301 is the permanent move for reads.
  const status = request.method === "GET" || request.method === "HEAD" ? 301 : 308;
  return new Response(null, {
    status,
    headers: {
      location: `https://${FRONT_DOOR}${url.pathname}${url.search}`,
      "cache-control": "no-store",
    },
  });
}

/** Sends a relayed request: the beacon (the one POST) through the gateway's binding, reads over the internet. */
export function sendRelayed(relayed, env) {
  return relayed.method === "POST" ? env[RUM.binding].fetch(relayed) : fetch(relayed);
}

const RELAY = /^\/edge\/([a-z-]+)(\/.*)$/;
const FORWARDED_HEADERS = ["accept", "if-none-match"];

/** The upstream request for a relayed path, or null when the path is not a relayed edge. */
export function relayRequest(request) {
  const url = new URL(request.url);
  const match = RELAY.exec(url.pathname);
  if (!match || !Object.hasOwn(EDGES, match[1])) return null;
  if (request.method === "POST" && match[1] === RUM.edge && match[2] === RUM.path && !url.search) {
    const headers = new Headers({ "content-type": "text/plain;charset=UTF-8" });
    const country = request.cf?.country;
    if (typeof country === "string") headers.set(RUM.countryHeader, country);
    return new Request(`https://${EDGES[RUM.edge]}${RUM.path}`, {
      method: "POST",
      headers,
      body: request.body,
      duplex: "half",
    });
  }
  if (request.method !== "GET" && request.method !== "HEAD") {
    return new Response(null, { status: 405, headers: { allow: "GET, HEAD" } });
  }
  const headers = new Headers();
  for (const name of FORWARDED_HEADERS) {
    const value = request.headers.get(name);
    if (value) headers.set(name, value);
  }
  return new Request(`https://${EDGES[match[1]]}${match[2]}${url.search}`, {
    method: request.method,
    headers,
  });
}
