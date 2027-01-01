import { hash, timingSafeEqual } from "node:crypto";
import { LRUCache } from "lru-cache";
import { env } from "./env";

// 서버마다 제 기억으로 센다: 데이터베이스가 답하지 않아도 화면은 열린다. 열쇠의 1분은 그 열쇠가 처음 온 때부터이고,
// 5만을 넘으면 가장 오래 안 온 열쇠부터 잊는다.
const windows = new LRUCache<string, { times: number }>({ max: 50_000, ttl: 60_000 });

// 우리 부하 시험의 토큰(플랫폼 계약 gongzzang_app.load_token_source)을 이 헤더(r2-connections
// visitor_rate_limit.load_token_header)에 실은 요청만 한도를 세지 않는다. 토큰이 설정되지 않았으면 아무도 면제되지 않는다.
export const LOAD_TOKEN_HEADER = "Foundation-Load-Token";

const digest = (text: string) => hash("sha256", text, "buffer");

/** 보낸 값이 우리 부하 시험의 토큰인지: 양쪽을 해시해 같은 길이로 모든 바이트를 비교한다(상수 시간). */
export function isOurLoadTest(headers: Headers, token = env.GONGZZANG_LOAD_TOKEN): boolean {
  const sent = headers.get(LOAD_TOKEN_HEADER);
  return !!token && sent !== null && timingSafeEqual(digest(sent), digest(token));
}

/** `key` 의 요청 하나를 세고, 이번 1분에 온 것이 `perMinute` 를 넘지 않았는지 답한다. */
export function checkRate(key: string, perMinute: number, headers: Headers): boolean {
  if (isOurLoadTest(headers)) return true;
  let window = windows.get(key);
  if (!window) {
    window = { times: 0 };
    windows.set(key, window);
  }
  window.times += 1;
  return window.times <= perMinute;
}
