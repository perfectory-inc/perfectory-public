import { env } from "./env";
import { getDb } from "./session/db";

// 미끄러지는 창을 고정 창 둘로 어림한다: 이번 창의 수 + 지난 창의 수 × 지난 창이 아직 겹치는 비율
// (지난 창 요청은 고르게 퍼졌다고 본다). 창 경계에 몰아 보내도 한도의 두 배를 못 넘는다. gongzzang-api 의 한도와
// 같은 표·같은 문장이고 키 앞머리만 다르다. 창 한 줄은 두 창 동안 살고 gongzzang-api 의 청소가 지운다.
const RATE_SQL = `WITH w AS (
    SELECT to_timestamp(floor(extract(epoch FROM now()) / $2) * $2) AS start,
           extract(epoch FROM now()) / $2 - floor(extract(epoch FROM now()) / $2) AS elapsed
  ), cur AS (
    INSERT INTO rate_limit_window (key, window_start, hits, expires_at)
    SELECT $1, w.start, 1, w.start + make_interval(secs => 2 * $2::double precision) FROM w
    ON CONFLICT (key, window_start) DO UPDATE SET hits = rate_limit_window.hits + 1
    RETURNING hits
  )
  SELECT (cur.hits + coalesce(prev.hits, 0) * (1 - w.elapsed))::double precision AS weighted
  FROM cur CROSS JOIN w
  LEFT JOIN rate_limit_window prev
    ON prev.key = $1 AND prev.window_start = w.start - make_interval(secs => $2::double precision)`;

// 우리 부하 시험의 토큰(플랫폼 계약 gongzzang_app.load_token_source)을 이 헤더(r2-connections
// visitor_rate_limit.load_token_header)에 실은 요청만 한도를 세지 않는다. 토큰이 설정되지 않았으면 아무도 면제되지 않는다.
export const LOAD_TOKEN_HEADER = "Foundation-Load-Token";

/** 보낸 값이 우리 부하 시험의 토큰인지: 양쪽을 해시해 같은 길이로 모든 바이트를 비교한다(상수 시간). */
export async function isOurLoadTest(
  headers: Headers,
  token: string | undefined = env.GONGZZANG_LOAD_TOKEN,
): Promise<boolean> {
  const sent = headers.get(LOAD_TOKEN_HEADER);
  if (!token || sent === null) return false;
  const encoder = new TextEncoder();
  const digest = async (text: string) =>
    new Uint8Array(await crypto.subtle.digest("SHA-256", encoder.encode(text)));
  const [left, right] = await Promise.all([digest(sent), digest(token)]);
  let difference = 0;
  for (let index = 0; index < left.length; index += 1)
    difference |= (left[index] ?? 0) ^ (right[index] ?? 0);
  return difference === 0;
}

export interface RateResult {
  allowed: boolean;
  remaining: number;
}

export async function checkRate(
  key: string,
  limit: number,
  windowSec: number,
  headers: Headers,
): Promise<RateResult> {
  if (await isOurLoadTest(headers)) return { allowed: true, remaining: limit };
  const { rows } = await getDb().query<{ weighted: number }>(RATE_SQL, [
    `web:${key}`,
    Math.max(1, windowSec),
  ]);
  const weighted = rows[0]?.weighted ?? Number.POSITIVE_INFINITY;
  return {
    allowed: weighted <= limit,
    remaining: Math.max(0, Math.floor(limit - weighted)),
  };
}
