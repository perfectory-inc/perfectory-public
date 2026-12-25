import { cookies } from "next/headers";
import { SID_COOKIE_NAME } from "./cookie";
import { freshSession, RefreshUnavailableError } from "./refresh";
import { getSession, type SessionData } from "./store";

/** 서버 화면의 세션(곧 끝나는 토큰은 갱신해서). 없으면 null, 지금 갱신할 수 없으면 던져서 오류 화면(다시 하기)이 떠요. */
export async function currentSession(): Promise<SessionData | null> {
  const sid = (await cookies()).get(SID_COOKIE_NAME)?.value;
  const session = sid ? await getSession(sid) : null;
  if (!sid || !session) return null;
  return freshSession(sid, session);
}

/** 로그인 없이도 보는 서버 화면의 세션(곧 끝나는 토큰은 갱신해서). 없거나 지금 갱신할 수 없으면 null 이에요. */
export async function optionalSession(): Promise<SessionData | null> {
  try {
    return await currentSession();
  } catch (error) {
    if (error instanceof RefreshUnavailableError) return null;
    throw error;
  }
}
