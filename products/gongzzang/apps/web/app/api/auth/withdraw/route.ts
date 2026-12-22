import { type NextRequest, NextResponse } from "next/server";
import { emitAuthEvent } from "@/lib/auth/internal-event";
import { env } from "@/lib/env";
import { problem } from "@/lib/http/problem";
import { buildEndSessionUrl, discoverAs, revokeRefreshToken } from "@/lib/oidc";
import { deleteSidCookie, SID_COOKIE_NAME } from "@/lib/session/cookie";
import { createMemberApi } from "@/lib/session/member-api";
import { denyToken, getSession, takeMemberSessions } from "@/lib/session/store";
import { siteOrigin } from "@/lib/site-origin";

/**
 * 탈퇴: 회원 API(`DELETE /v1/members/me`, API 관문 경유)가 202 로 받은 뒤에만 이 사람의 세션을 전부 지우고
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

  const base = env.NEXT_PUBLIC_PLATFORM_API_BASE_URL;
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

  // 다른 기기의 세션까지 지운다. 지운 세션마다 남은 접근 토큰을 거부하고 refresh token 을 폐기한다.
  const now = Math.floor(Date.now() / 1000);
  const sessions = await takeMemberSessions(session.sub);
  for (const each of [session, ...sessions.filter((s) => s.jti !== session.jti)]) {
    await denyToken(each.jti, Math.max(1, each.exp - now));
    if (each.refresh_token) {
      await revokeRefreshToken({
        issuer: env.ZITADEL_ISSUER,
        clientId: env.ZITADEL_CLIENT_ID,
        refresh_token: each.refresh_token,
      }).catch((err: unknown) => {
        console.error("[auth/withdraw] refresh token revocation failed:", err);
      });
    }
  }
  await emitAuthEvent("Logout", { user_sub: session.sub, jti: session.jti });

  const redirectOrigin = siteOrigin();
  const endUrl = await discoverAs(env.ZITADEL_ISSUER)
    .then((as) =>
      buildEndSessionUrl(as, {
        clientId: env.ZITADEL_CLIENT_ID,
        idTokenHint: session.id_token,
        postLogoutRedirectUri: `${redirectOrigin}/`,
      }),
    )
    .catch((err: unknown) => {
      console.error("[auth/withdraw] discovery failed; signing out locally only:", err);
      return null;
    });

  return new NextResponse(null, {
    status: 302,
    headers: { Location: endUrl ?? "/", "Set-Cookie": deleteSidCookie() },
  });
}
