import type { Route } from "next";
import { cookies } from "next/headers";
import { redirect } from "next/navigation";
import { ROUTES } from "@/lib/routes";
import { SID_COOKIE_NAME } from "./cookie";
import { freshSession, RefreshUnavailableError } from "./refresh";
import { getSession, type SessionData } from "./store";

async function currentSession(): Promise<SessionData | null> {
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

/** 서버 화면이 쓰는 로그인 세션(곧 끝나는 토큰은 갱신해서). 없으면 로그인으로, 지금 갱신할 수 없으면 오류 화면(다시 하기)으로 보내요. */
export async function requireSession(): Promise<SessionData> {
  const fresh = await currentSession();
  if (!fresh) redirect(ROUTES.login as Route);
  return fresh;
}
