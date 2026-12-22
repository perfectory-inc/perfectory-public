import { randomBytes } from "node:crypto";
import { getDb } from "./db";

/** Session sid cookie + session row TTL (refresh_token 만료 일치 — 30일). */
export const REFRESH_TTL_SEC = 30 * 24 * 60 * 60;

export interface SessionData {
  sub: string; // Zitadel sub
  jti: string; // current access_token JTI
  /** 부여된 역할 전부(정렬). 빈 목록이면 역할 없음. */
  roles: string[];
  access_token: string;
  refresh_token: string;
  id_token: string; // back-channel logout 용
  exp: number; // access_token exp (epoch sec)
  issuer?: string; // access_token 을 낸 발급자 (적기 전에 만든 세션에는 없다)
}

export async function createSession(data: SessionData, ttlSec: number): Promise<string> {
  const sid = randomBytes(32).toString("hex");
  await getDb().query(
    "INSERT INTO web_session (sid, data, expires_at) VALUES ($1, $2, now() + make_interval(secs => $3))",
    [sid, data, ttlSec],
  );
  return sid;
}

export async function getSession(sid: string): Promise<SessionData | null> {
  const { rows } = await getDb().query(
    "SELECT data FROM web_session WHERE sid = $1 AND expires_at > now()",
    [sid],
  );
  return parseSession(rows[0]?.data);
}

/**
 * 세션을 읽으면서 지운다(DELETE ... RETURNING 한 번). 로그아웃이 쓴다: 읽기와 지우기 사이에 refresh 의
 * 쓰기가 끼어들 틈이 없어, 돌려받은 세션이 이 sid 의 마지막 토큰이다 — 그 jti 를 거부하고 그 refresh
 * token 을 폐기하면 이 sid 로 만든 것이 모두 끝난다(보안 감사 run-1 NV-19, W125).
 */
export async function takeSession(sid: string): Promise<SessionData | null> {
  const { rows } = await getDb().query(
    "DELETE FROM web_session WHERE sid = $1 RETURNING data, expires_at > now() AS live",
    [sid],
  );
  return rows[0]?.live ? parseSession(rows[0].data) : null;
}

function parseSession(data: unknown): SessionData | null {
  if (
    typeof data !== "object" ||
    data === null ||
    typeof (data as SessionData).sub !== "string" ||
    typeof (data as SessionData).jti !== "string" ||
    !Array.isArray((data as SessionData).roles) ||
    !(data as SessionData).roles.every((r) => typeof r === "string") ||
    typeof (data as SessionData).access_token !== "string" ||
    typeof (data as SessionData).refresh_token !== "string" ||
    typeof (data as SessionData).id_token !== "string" ||
    typeof (data as SessionData).exp !== "number" ||
    !["string", "undefined"].includes(typeof (data as SessionData).issuer)
  ) {
    return null;
  }
  return data as SessionData;
}

/** 그 사람(sub)의 세션을 전부 지우고, 살아 있던 것을 돌려준다(탈퇴: 다른 기기의 세션도 끝낸다). */
export async function takeMemberSessions(sub: string): Promise<SessionData[]> {
  const { rows } = await getDb().query(
    "DELETE FROM web_session WHERE data->>'sub' = $1 RETURNING data, expires_at > now() AS live",
    [sub],
  );
  return rows.flatMap((row) => {
    const session = row.live ? parseSession(row.data) : null;
    return session ? [session] : [];
  });
}

export async function deleteSession(sid: string): Promise<void> {
  await getDb().query("DELETE FROM web_session WHERE sid = $1", [sid]);
}

/**
 * refresh 한 토큰으로 세션을 바꾼다 — 세션이 아직 살아 있고 그 access token 이 `currentJti` 일 때만
 * (UPDATE 한 번의 조건으로). 그사이 로그아웃이 세션을 가져갔거나 다른 요청이 바꿨으면 아무것도
 * 쓰지 않고 `false`: 지운 세션을 되살려 30일 살리던 쓰기(NV-19)는 일어날 수 없다.
 */
export async function replaceSessionIfCurrent(
  sid: string,
  currentJti: string,
  next: SessionData,
  ttlSec: number,
): Promise<boolean> {
  const { rowCount } = await getDb().query(
    `UPDATE web_session SET data = $3, expires_at = now() + make_interval(secs => $4)
     WHERE sid = $1 AND expires_at > now() AND data->>'jti' = $2`,
    [sid, currentJti, next, ttlSec],
  );
  return rowCount === 1;
}

/**
 * jti 를 ttl 초 동안 거부한다. gongzzang-api 가 같은 표(`denied_token`)를 읽어 그 접근 토큰을 401 로
 * 돌려보낸다. 이미 더 오래 거부 중이면 그 시각을 지킨다.
 */
export async function denyToken(jti: string, ttlSec: number): Promise<void> {
  await getDb().query(
    `INSERT INTO denied_token (jti, expires_at) VALUES ($1, now() + make_interval(secs => $2))
     ON CONFLICT (jti) DO UPDATE SET expires_at = GREATEST(denied_token.expires_at, EXCLUDED.expires_at)`,
    [jti, ttlSec],
  );
}
