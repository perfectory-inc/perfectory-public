import { type NextRequest, NextResponse } from "next/server";
import { emitAuthEvent } from "@/lib/auth/internal-event";
import { env } from "@/lib/env";
import { buildEndSessionUrl, discoverAs, revokeRefreshToken } from "@/lib/oidc";
import { deleteSidCookie, SID_COOKIE_NAME } from "@/lib/session/cookie";
import { getRedis } from "@/lib/session/redis";
import { takeSession } from "@/lib/session/store";

export async function POST(req: NextRequest) {
  const sid = req.cookies.get(SID_COOKIE_NAME)?.value;
  if (!sid) {
    return new NextResponse(null, {
      status: 302,
      headers: { Location: "/" },
    });
  }

  // 읽기와 지우기를 한 번에(GETDEL): 진행 중인 refresh 는 이 뒤로 세션을 다시 쓰지 못하고
  // (`replaceSessionIfCurrent`), 이 앞에 썼다면 여기서 받은 것이 그 새 토큰이다 — 어느 쪽이든
  // 아래의 거부·폐기가 이 sid 의 마지막 토큰에 닿는다(보안 감사 run-1 NV-19, W125).
  const session = await takeSession(sid);
  if (!session) {
    return new NextResponse(null, {
      status: 302,
      headers: { Location: "/", "Set-Cookie": deleteSidCookie() },
    });
  }

  // JTI denylist 추가 (남은 access_token TTL 만큼). 세션은 이미 없어 새 refresh 가 시작될 수 없다.
  const remainingSec = Math.max(1, session.exp - Math.floor(Date.now() / 1000));
  await getRedis().set(`jti:deny:${session.jti}`, "1", "EX", remainingSec);

  // audit_log emit — emitAuthEvent helper 가 X-Internal-Auth header + best-effort 처리.
  await emitAuthEvent("Logout", { user_sub: session.sub, jti: session.jti });

  // refresh token 을 IdP 에서 폐기한다(RFC 7009). 실패해도 로컬 로그아웃은 끝낸다 — 세션은 이미 지웠다.
  if (session.refresh_token) {
    await revokeRefreshToken({
      issuer: env.ZITADEL_ISSUER,
      clientId: env.ZITADEL_CLIENT_ID,
      refresh_token: session.refresh_token,
    }).catch((err: unknown) => {
      console.error("[auth/logout] refresh token revocation failed:", err);
    });
  }

  // RP-initiated logout — 주소는 발견 문서의 end_session_endpoint. post_logout_redirect_uri 는 전체 URL.
  const redirectOrigin = new URL(env.ZITADEL_REDIRECT_URI).origin;
  const endUrl = await discoverAs(env.ZITADEL_ISSUER)
    .then((as) =>
      buildEndSessionUrl(as, {
        clientId: env.ZITADEL_CLIENT_ID,
        idTokenHint: session.id_token,
        postLogoutRedirectUri: `${redirectOrigin}/`,
      }),
    )
    .catch((err: unknown) => {
      console.error("[auth/logout] discovery failed; signing out locally only:", err);
      return null;
    });

  return new NextResponse(null, {
    status: 302,
    headers: { Location: endUrl ?? "/", "Set-Cookie": deleteSidCookie() },
  });
}

export async function GET(req: NextRequest) {
  return POST(req);
}
