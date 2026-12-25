// Which browser origins may read an edge Worker, and what they are told. Shared by every gateway.

/// The comma-separated origins of a Worker's setting, or null when one is not an exact http(s) origin.
export function parseAllowedOrigins(raw: string): ReadonlySet<string> | null {
  const origins = new Set<string>();
  for (const field of raw.split(",")) {
    const value = field.trim();
    if (value === "") continue;
    try {
      const parsed = new URL(value);
      if (
        !["http:", "https:"].includes(parsed.protocol) ||
        parsed.origin !== value ||
        parsed.username !== "" ||
        parsed.password !== ""
      ) {
        return null;
      }
      origins.add(value);
    } catch {
      return null;
    }
  }
  return origins;
}

export function corsHeaders(origin: string | null, allowed: ReadonlySet<string>): Headers {
  const headers = new Headers({ Vary: "Origin" });
  if (origin !== null && allowed.has(origin)) {
    headers.set("Access-Control-Allow-Origin", origin);
    headers.set("Access-Control-Expose-Headers", "ETag");
  }
  return headers;
}

export function withCors(response: Response, origin: string | null, allowed: ReadonlySet<string>): Response {
  const headers = new Headers(response.headers);
  for (const [name, value] of corsHeaders(origin, allowed)) headers.set(name, value);
  return new Response(response.body, {
    status: response.status,
    statusText: response.statusText,
    headers,
  });
}

/// The answer to an OPTIONS request of a read-only path: GET and HEAD, with If-None-Match as the one request header.
export function preflight(request: Request, origin: string | null, allowed: ReadonlySet<string>): Response {
  const method = request.headers.get("Access-Control-Request-Method");
  const requested = request.headers.get("Access-Control-Request-Headers");
  if (
    origin === null ||
    !["GET", "HEAD"].includes(method ?? "") ||
    (requested !== null && requested.toLowerCase() !== "if-none-match")
  ) {
    return new Response(null, { status: 403 });
  }
  const headers = corsHeaders(origin, allowed);
  headers.set("Access-Control-Allow-Methods", "GET, HEAD, OPTIONS");
  headers.set("Access-Control-Allow-Headers", "If-None-Match");
  headers.set("Access-Control-Max-Age", "86400");
  return new Response(null, { status: 204, headers });
}
