// Naver's user endpoint, flat (contract identity.member_login.naver_userinfo): Zitadel's generic OAuth provider calls it
// with the member's Naver access token and reads the user id as one top-level key. Naver's /v1/nid/me nests the profile
// under `response`. This answers that object alone. It stores nothing and logs nothing: the token goes to Naver as it
// came and nowhere else.
// shortcut: Zitadel's generic OAuth reads its id attribute as one top-level key (internal/idp/providers/oauth/mapper.go
// GetID), so it cannot reach Naver's response.id; delete this Worker once Zitadel maps a nested id attribute.

const NAVER_PROFILE = "https://openapi.naver.com/v1/nid/me";

/** The answer to one request; `send` is fetch, a test's stand-in. */
export async function answer(request, send) {
  const url = new URL(request.url);
  if (request.method !== "GET" || url.pathname !== "/v1/nid/me") return flat(404, { error: "not_found" });
  const authorization = request.headers.get("authorization") ?? "";
  if (!/^Bearer \S+$/.test(authorization)) return flat(401, { error: "missing_token" });
  const upstream = await send(NAVER_PROFILE, { headers: { authorization, accept: "application/json" } }).catch(() => null);
  if (upstream === null) return flat(502, { error: "naver_unreachable" });
  const body = await upstream.json().catch(() => null);
  // Naver answers 200 with resultcode "00" and the profile under `response`; anything else is passed on as its status.
  if (!upstream.ok || body?.resultcode !== "00" || typeof body.response?.id !== "string") {
    return flat(upstream.ok ? 502 : upstream.status, { error: "naver_refused" });
  }
  return flat(200, body.response);
}

function flat(status, body) {
  return Response.json(body, { status, headers: { "cache-control": "no-store" } });
}

export default {
  fetch: (request) => answer(request, fetch),
};
