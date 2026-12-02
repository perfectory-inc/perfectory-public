import { randomBytes } from "node:crypto";
import { getRedis } from "./redis";

/** Session sid cookie + Redis entry TTL (refresh_token 만료 일치 — 30일). */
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
}

const KEY = (sid: string) => `session:${sid}`;

export async function createSession(data: SessionData, ttlSec: number): Promise<string> {
  const sid = randomBytes(32).toString("hex");
  await getRedis().set(KEY(sid), JSON.stringify(data), "EX", ttlSec);
  return sid;
}

export async function getSession(sid: string): Promise<SessionData | null> {
  return parseSession(await getRedis().get(KEY(sid)));
}

/**
 * 세션을 읽으면서 지운다(GETDEL 한 번). 로그아웃이 쓴다: 읽기와 지우기 사이에 refresh 의 쓰기가
 * 끼어들 틈이 없어, 돌려받은 세션이 이 sid 의 마지막 토큰이다 — 그 jti 를 거부하고 그 refresh
 * token 을 폐기하면 이 sid 로 만든 것이 모두 끝난다(보안 감사 run-1 NV-19, W125).
 */
export async function takeSession(sid: string): Promise<SessionData | null> {
  return parseSession(await getRedis().getdel(KEY(sid)));
}

function parseSession(raw: string | null): SessionData | null {
  if (!raw) return null;
  let data: unknown;
  try {
    data = JSON.parse(raw);
  } catch {
    return null;
  }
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
    typeof (data as SessionData).exp !== "number"
  ) {
    return null;
  }
  return data as SessionData;
}

export async function deleteSession(sid: string): Promise<void> {
  await getRedis().del(KEY(sid));
}

// 비교 후 쓰기: 세션이 아직 있고 그 jti 가 refresh 를 시작할 때 읽은 것일 때만 바꾼다.
const REPLACE_IF_CURRENT_LUA = `
local raw = redis.call("GET", KEYS[1])
if not raw then return 0 end
local ok, stored = pcall(cjson.decode, raw)
if not ok or type(stored) ~= "table" or stored.jti ~= ARGV[1] then return 0 end
redis.call("SET", KEYS[1], ARGV[2], "EX", tonumber(ARGV[3]))
return 1`;

/**
 * refresh 한 토큰으로 세션을 바꾼다 — 세션이 아직 있고 그 access token 이 `currentJti` 일 때만
 * (Redis 안에서 한 번에). 그사이 로그아웃이 세션을 가져갔거나 다른 요청이 바꿨으면 아무것도
 * 쓰지 않고 `false`: 지운 세션을 되살려 30일 살리던 쓰기(NV-19)는 이제 일어날 수 없다.
 */
export async function replaceSessionIfCurrent(
  sid: string,
  currentJti: string,
  next: SessionData,
  ttlSec: number,
): Promise<boolean> {
  const written = await getRedis().eval(
    REPLACE_IF_CURRENT_LUA,
    1,
    KEY(sid),
    currentJti,
    JSON.stringify(next),
    String(ttlSec),
  );
  return written === 1;
}
