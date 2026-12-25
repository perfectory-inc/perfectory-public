import { ROUTES } from "@/lib/routes";

/** 지금 여는 주소(경로와 물음표 뒤)를 서버 화면에 알리는 요청의 머리. `proxy.ts` 가 늘 새로 적어요: 레이아웃은 주소를 받지 못해요. */
export const HERE_HEADER = "x-here";

/** returnTo 를 풀 때만 쓰는 가짜 origin. 풀린 결과의 origin 이 이것이 아니면 다른 곳으로 가는 주소다. */
const RETURN_TO_BASE = "https://return-to.invalid";

/**
 * returnTo 값을 same-origin path 로만 제한.
 * 외부 URL / scheme 시도 → `/me` 로 fallback.
 * Open redirect 차단 (security-critical).
 *
 * 글자 검사만으로는 모자란다: 브라우저의 URL 파서(WHATWG)는 탭·개행을 지우고 풀기 때문에
 * "/<TAB>/evil.com" 은 "//evil.com" 이 된다(보안 감사 run-1 NV-20, W125). 그래서 같은 파서로
 * 풀어 origin 이 그대로인지 보고, 돌려주는 값도 풀린 path 로 정규화한다.
 */
export function sanitizeReturnTo(value: string | null | undefined): string {
  if (!value || typeof value !== "string") return ROUTES.me.index;
  // path 만 허용 — "/foo", "/foo?bar=1", "/foo#x"
  if (!value.startsWith("/")) return ROUTES.me.index;
  // protocol-relative URL 차단 ("//evil.com")
  if (value.startsWith("//")) return ROUTES.me.index;
  // backslash 우회 차단 ("/\evil.com")
  if (value.includes("\\")) return ROUTES.me.index;
  let parsed: URL;
  try {
    parsed = new URL(value, RETURN_TO_BASE);
  } catch {
    return ROUTES.me.index;
  }
  if (parsed.origin !== RETURN_TO_BASE) return ROUTES.me.index;
  // "." 과 ".." 을 풀면 앞의 글자 검사를 지난 값도 "//" 로 시작할 수 있다.
  if (parsed.pathname.startsWith("//")) return ROUTES.me.index;
  return `${parsed.pathname}${parsed.search}${parsed.hash}`;
}

/** 먼저 답할 화면(`first`)의 주소. 답하고 나면 `next` 로 돌아와요. */
export const toAnswer = (first: string, next: string): string =>
  `${first}?${new URLSearchParams({ returnTo: next })}`;
