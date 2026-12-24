import type { NextRequest } from "next/server";
import { env } from "@/lib/env";
import { problem } from "@/lib/http/problem";
import { SID_COOKIE_NAME } from "@/lib/session/cookie";
import { signOutEverywhere } from "@/lib/session/everywhere";
import { createMemberApi } from "@/lib/session/member-api";
import { getSession } from "@/lib/session/store";

/**
 * 탈퇴: 회원 API(`DELETE /v1/members/me`)가 202 로 받은 뒤에만 이 사람의 세션을 전부 지우고
 * 그 접근 토큰을 거부하고 refresh token 을 폐기한 다음 로그아웃한다. 202 가 아니면 아무것도 지우지 않는다 —
 * 탈퇴가 접수되지 않았는데 로그아웃만 되면 회원은 탈퇴한 줄 안다.
 */
export async function POST(req: NextRequest) {
  const sid = req.cookies.get(SID_COOKIE_NAME)?.value;
  const session = sid ? await getSession(sid) : null;
  if (!session) {
    return problem({
      type: "auth/no-session",
      title: "로그인이 필요합니다.",
      status: 401,
    }).toResponse();
  }

  const base = env.FOUNDATION_PLATFORM_MEMBER_API_URL;
  const answer = await createMemberApi(session)
    .delete(`${base}/v1/members/me`, {
      prefix: "",
      throwHttpErrors: false,
      retry: { limit: 1, methods: [] },
    })
    .catch(() => null);
  if (answer?.status !== 202) {
    // 401 은 새 토큰으로도 거절된 것이다(createMemberApi 가 한 번 다시 보냈다): 다시 로그인해야 한다.
    const status = answer?.status === 401 ? 401 : 502;
    console.error(
      "[auth/withdraw] member API refused the withdrawal: %s",
      answer?.status ?? "network",
    );
    return problem({
      type: "auth/withdraw-failed",
      title: "탈퇴를 접수하지 못했습니다.",
      status,
    }).toResponse();
  }

  // 화면이 답을 읽고 옮겨 간다: 접수되지 않은 까닭은 그 자리에서 말한다.
  return signOutEverywhere(session);
}
