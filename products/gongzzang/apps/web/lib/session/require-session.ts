import type { Route } from "next";
import { cookies } from "next/headers";
import { redirect } from "next/navigation";
import { ROUTES } from "@/lib/routes";
import { SID_COOKIE_NAME } from "./cookie";
import { freshSession } from "./refresh";
import { getSession, type SessionData } from "./store";

/** 서버 화면이 쓰는 로그인 세션(곧 끝나는 토큰은 갱신해서). 없으면 null 이에요(로그인 없이 보는 화면). */
export async function optionalSession(): Promise<SessionData | null> {
  const sid = (await cookies()).get(SID_COOKIE_NAME)?.value;
  const session = sid ? await getSession(sid) : null;
  if (!sid || !session) return null;
  return freshSession(sid, session);
}

/** 서버 화면이 쓰는 로그인 세션(곧 끝나는 토큰은 갱신해서). 없으면 로그인으로 보내요. */
export async function requireSession(): Promise<SessionData> {
  const fresh = await optionalSession();
  if (!fresh) redirect(ROUTES.login as Route);
  return fresh;
}
