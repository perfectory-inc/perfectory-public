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
