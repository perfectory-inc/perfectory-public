import { parseAllowedOrigins, preflight, withCors } from "@perfectory/edge-worker/cors";
import connectionContract from "../../../../config/r2-connections.contract.json";

const policy = connectionContract.profile_gateway;
// The industrial-complex documents: the index, the one replaced object, and the per-complex profiles,
// create-only and named by their artifact id. A document's public path is its key with key_root swapped for
// request_prefix (/v1/industrial-complexes/...), the same root the index names its profiles under.
const documents = connectionContract.industrial_complex_documents;
const profilePath = new RegExp(`^(?:${documents.profile_path_pattern})$`);

interface Env {
  [binding: string]: string | Pick<R2Bucket, "get">;
}

function canonicalObjectKey(url: URL): string | null {
  if (url.search !== "" || !url.pathname.startsWith(documents.request_prefix)) return null;
  const key = `${documents.key_root}${url.pathname.slice(documents.request_prefix.length)}`;
  return key === documents.index_object || profilePath.test(key) ? key : null;
}

function objectHeaders(object: R2Object, isIndex: boolean): Headers {
  return new Headers({
    // The index is replaced, so it is revalidated by ETag on every read; a profile never changes.
    "Cache-Control": isIndex ? documents.index_cache_control : policy.cache_control,
    "Content-Length": object.size.toString(),
    "Content-Type": policy.content_type,
    ETag: object.httpEtag,
    "X-Content-Type-Options": "nosniff",
  });
}

async function fetchProfile(
  request: Request,
  env: Env,
  ctx: ExecutionContext,
): Promise<Response> {
  const key = canonicalObjectKey(new URL(request.url));
  if (key === null) return new Response(null, { status: 404 });
  if (!["GET", "HEAD", "OPTIONS"].includes(request.method)) {
    return new Response(null, {
      status: 405,
      headers: { Allow: "GET, HEAD, OPTIONS" },
    });
  }

  const bucket = env[policy.r2_binding];
  const rawAllowedOrigins = env[policy.allowed_origins_binding];
  if (
    typeof rawAllowedOrigins !== "string" ||
    typeof bucket !== "object" ||
    bucket === null ||
    !("get" in bucket)
  ) {
    return new Response(null, { status: 500 });
  }
  const allowed = parseAllowedOrigins(rawAllowedOrigins);
  if (allowed === null) return new Response(null, { status: 500 });
  const origin = request.headers.get("Origin");
  if (origin !== null && !allowed.has(origin)) return new Response(null, { status: 403 });
  if (request.method === "OPTIONS") return preflight(request, origin, allowed);

  const isIndex = key === documents.index_object;
  if (request.method === "GET" && !isIndex) {
    const ifNoneMatch = request.headers.get("If-None-Match");
    const cacheRequest =
      ifNoneMatch === null
        ? new Request(request.url)
        : new Request(request.url, { headers: { "If-None-Match": ifNoneMatch } });
    const cached = await caches.default.match(cacheRequest);
    if (cached !== undefined) return withCors(cached, origin, allowed);
  }

  const object = await bucket.get(key, { onlyIf: request.headers });
  if (object === null) return new Response(null, { status: 404 });
  const headers = objectHeaders(object, isIndex);
  if (!("body" in object)) {
    return withCors(new Response(null, { status: 304, headers }), origin, allowed);
  }
  const response = new Response(object.body, { status: 200, headers });
  if (request.method === "GET" && !isIndex) {
    const cacheRequest = new Request(request.url);
    ctx.waitUntil(caches.default.put(cacheRequest, response.clone()));
  }
  return withCors(response, origin, allowed);
}

export default {
  fetch(request: Request, env: Env, ctx: ExecutionContext): Promise<Response> {
    return fetchProfile(request, env, ctx);
  },
};

export { canonicalObjectKey, fetchProfile };
