// The issuer's edge: each visitor's requests counted (contract identity.rate_limit), then passed as they came to the
// tunnel behind this hostname. The zone's own rate limiting counts the address that connected, which behind the Seoul
// front is CloudFront's for everyone.

import { visitorAddress, visitorKey } from "./visitor.mjs";

/** The answer to `request`, asking its origin with `send` (fetch). `now` is in Unix seconds. */
export async function answer(request, env, send, now = Date.now() / 1000) {
  const { pathname } = new URL(request.url);
  const address = visitorAddress(request, env);
  const loadTest = address === env.LOAD_ADDRESS && now < Number(env.LOAD_UNTIL);
  if (!loadTest && !env.UNCOUNTED_PATHS.split(",").some((path) => pathname.startsWith(path))) {
    const { success } = await env.VISITOR_RATE_LIMIT.limit({ key: visitorKey(address) });
    if (!success) {
      return new Response("요청이 너무 잦습니다. 잠시 뒤에 다시 해 주세요.", {
        status: 429,
        headers: { "content-type": "text/plain; charset=utf-8", "cache-control": "no-store", "retry-after": env.RETRY_AFTER_SECONDS },
      });
    }
  }
  return send(request);
}

export default { fetch: (request, env) => answer(request, env, fetch) };
