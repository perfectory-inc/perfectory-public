import type { Route } from "next";
import { redirect } from "next/navigation";
import { ROUTES } from "@/lib/routes";
import { currentMember, type Member, SessionUnavailable } from "./members";

/** 로그인 없이도 보는 서버 화면의 회원. 없거나 지금 토큰을 새로 받을 수 없으면 null 이에요. */
export async function optionalSession(): Promise<Member | null> {
  try {
    return await currentMember();
  } catch (error) {
    if (error instanceof SessionUnavailable) return null;
    throw error;
  }
}

/** 서버 화면이 쓰는 로그인한 회원. 없으면 로그인으로, 지금 토큰을 새로 받을 수 없으면 오류 화면(다시 하기)으로 보내요. */
export async function requireSession(): Promise<Member> {
  const member = await currentMember();
  if (!member) redirect(ROUTES.login as Route);
  return member;
}
