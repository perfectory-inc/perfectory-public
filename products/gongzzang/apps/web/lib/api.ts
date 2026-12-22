import ky, { isHTTPError } from "ky";
import { env } from "./env";

/**
 * SP-Obs T2: 모든 outbound 요청에 `X-Request-Id` 자동 추가.
 *
 * `crypto.randomUUID()` 가 SSR + CSR 모두 동작 (Node 19+ / 모든 모던 브라우저).
 * 응답 header `x-request-id` 가 echo 되면 같은 ID — backend 가 그대로 받음
 * 일관성. inbound (서버에서 client 로 push) 는 SSE/WebSocket FU 80 단계에서.
 */
function generateRequestId(): string {
  if (typeof crypto !== "undefined" && typeof crypto.randomUUID === "function") {
    return `req_${crypto.randomUUID().replace(/-/g, "").slice(0, 26).toUpperCase()}`;
  }
  // 매우 오래된 환경 fallback — Math.random 은 entropy 약함이라 dev 만 수용.
  return `req_${Math.random().toString(36).slice(2, 12).toUpperCase()}`;
}

/**
 * Frontend → /api/proxy/[...path] → services/gongzzang-api 호출 ky client.
 *
 * 직접 services/gongzzang-api 호출 X — 항상 Next.js proxy route 통과.
 * (httpOnly cookie 검증 + secrets server-only)
 *
 * SP6-i 가 추가:
 *   - 로그인한 화면의 읽기가 401 → 화면을 다시 불러온다(세션이 끝났다: 공개 화면은 손님으로, 회원 화면은 로그인으로)
 *
 * SP-Obs T2 가 추가:
 *   - 모든 요청에 `X-Request-Id: req_<26 alphanumeric>` 자동 부여
 */
import { API } from "@/lib/routes";
import { isSignedIn } from "@/lib/session/signed-in";

export const api = ky.create({
  prefix: API.proxy.base,
  retry: {
    limit: 1,
    methods: ["get"],
  },
  // Past what our server waits for the API, so its answer is the one shown.
  timeout: 24_000,
  hooks: {
    beforeRequest: [
      ({ request }) => {
        if (!request.headers.has("x-request-id")) {
          request.headers.set("x-request-id", generateRequestId());
        }
      },
    ],
    beforeError: [
      ({ error }) => {
        // 쓰기의 401 은 부른 화면이 말한다: 다시 불러오면 적던 내용이 사라진다.
        if (
          isHTTPError(error) &&
          error.response.status === 401 &&
          error.request.method === "GET" &&
          isSignedIn()
        ) {
          window.location.reload();
        }
        return error;
      },
    ],
  },
});

/**
 * Server-side direct API client (Route Handler / Server Component 만).
 * Browser bundle 에 포함되지 않음.
 */
export function createServerApi(authHeader?: string) {
  return ky.create({
    prefix: env.GONGZZANG_API_URL,
    // Past the API's own limit; the retries of a read share it.
    timeout: 23_000,
    totalTimeout: 23_000,
    headers: authHeader ? { Authorization: authHeader } : {},
  });
}
