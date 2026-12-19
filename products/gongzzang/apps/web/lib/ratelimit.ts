import { getDb } from "./session/db";

// 고정 창: 한 키의 한 창에 들어온 요청 수를 한 문장으로 세고 돌려받는다 (gongzzang-api 의 한도와 같은 표,
// 키 앞머리만 다르다). 만료된 창은 없는 것과 같고 gongzzang-api 의 청소가 지운다.
const RATE_SQL = `INSERT INTO rate_limit_window (key, window_start, hits, expires_at)
  SELECT $1, w.start, 1, w.start + make_interval(secs => $2::double precision)
  FROM (SELECT to_timestamp(floor(extract(epoch FROM now()) / $2) * $2) AS start) w
  ON CONFLICT (key, window_start) DO UPDATE SET hits = rate_limit_window.hits + 1
  RETURNING hits`;

export interface RateResult {
  allowed: boolean;
  remaining: number;
}

export async function checkRate(
  key: string,
  limit: number,
  windowSec: number,
): Promise<RateResult> {
  const { rows } = await getDb().query<{ hits: number }>(RATE_SQL, [
    `web:${key}`,
    Math.max(1, windowSec),
  ]);
  const hits = rows[0]?.hits ?? Number.POSITIVE_INFINITY;
  return { allowed: hits <= limit, remaining: Math.max(0, limit - hits) };
}
