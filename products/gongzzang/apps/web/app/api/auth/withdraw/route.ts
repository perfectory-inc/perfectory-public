import type { NextRequest } from "next/server";
import { problem } from "@/lib/http/problem";
import { numberOf } from "@/lib/platform/request-number";
import { SERVICE_ORIGIN, sendAs } from "@/lib/platform/server";
import { signOutEverywhere } from "@/lib/session/everywhere";
import { type Member, memberOf, members } from "@/lib/session/members";
import { fromOurSite } from "@/lib/site-origin";

/** 회원 서비스가 탈퇴에 답한 상태. 답하지 못했으면 null 이에요. */
async function askToLeave(member: Member): Promise<number | null> {
  const address = `${SERVICE_ORIGIN.member}/v1/me`;
  return sendAs(member, address, { method: "DELETE" }).then(
    ({ status }) => status,
    () => null,
  );
}

/**
 * 탈퇴: 회원 서비스(`DELETE /v1/me`)가 202 로 받은 뒤에만 이 사람의 세션을 전부 지우고
 * refresh token 을 폐기한 다음 로그아웃한다. 202 가 아니면 아무것도 지우지 않는다 —
 * 탈퇴가 접수되지 않았는데 로그아웃만 되면 회원은 탈퇴한 줄 안다.
 */
export async function POST(req: NextRequest) {
  const refused = (type: string, title: string, status: 401 | 403 | 502) =>
    problem({ type, title, status }).toResponse();

  if (!fromOurSite(req)) return refused("auth/other-origin", "이 화면에서 할 수 없습니다.", 403);
  const cookie = req.cookies.get(members.cookieName)?.value;
  // 토큰을 지금 새로 받을 수 없으면 로그인이 끝난 게 아니라 접수하지 못한 거예요.
  const member = await memberOf(cookie).catch(() => undefined);
  if (member === null) return refused("auth/no-session", "로그인이 필요합니다.", 401);

  const answer = member ? await askToLeave(member) : null;
  if (!member || answer !== 202) {
    console.error(
      "[auth/withdraw] %s the withdrawal was not taken: %s",
      numberOf(req.headers),
      answer ?? "no answer",
    );
    // 401 은 새 토큰으로도 거절된 것이다(sendAs 가 한 번 다시 보냈다): 다시 로그인해야 한다.
    const status = answer === 401 ? 401 : 502;
    return refused("auth/withdraw-failed", "탈퇴를 접수하지 못했습니다.", status);
  }

  // 화면이 답을 읽고 옮겨 간다: 접수되지 않은 까닭은 그 자리에서 말한다.
  return signOutEverywhere(member);
}
