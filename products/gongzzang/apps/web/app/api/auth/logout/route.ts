import { type NextRequest, NextResponse } from "next/server";
import { recordSignOut } from "@/lib/auth/sign-out";
import { env } from "@/lib/env";
import { buildEndSessionUrl, discoverAs, revokeRefreshToken } from "@/lib/oidc";
import { ROUTES } from "@/lib/routes";
import { deleteSidCookie, SID_COOKIE_NAME } from "@/lib/session/cookie";
import { denyToken, takeSession } from "@/lib/session/store";
import { siteOrigin } from "@/lib/site-origin";
import { sanitizeReturnTo } from "@/lib/url";

/** `returnTo` 가 있으면 다른 계정으로 바로 다시 로그인하고 그리로 간다. 없으면 로그아웃한 첫 화면이다. */
async function loginAgain(req: NextRequest): Promise<string | null> {
  const returnTo = (await req.formData().catch(() => null))?.get("returnTo");
  if (typeof returnTo !== "string") return null;
  return `${ROUTES.login}?${new URLSearchParams({ returnTo: sanitizeReturnTo(returnTo) })}`;
}

export async function POST(req: NextRequest) {
  const again = await loginAgain(req);
  const sid = req.cookies.get(SID_COOKIE_NAME)?.value;
  if (!sid) {
    return new NextResponse(null, {
      status: 302,
      headers: { Location: again ?? "/" },
    });
  }

  // 읽기와 지우기를 한 번에(DELETE … RETURNING): 진행 중인 refresh 는 이 뒤로 세션을 다시 쓰지 못하고
  // (`replaceSessionIfCurrent`), 이 앞에 썼다면 여기서 받은 것이 그 새 토큰이다 — 어느 쪽이든
  // 아래의 거부·폐기가 이 sid 의 마지막 토큰에 닿는다(보안 감사 run-1 NV-19, W125).
  const session = await takeSession(sid);
  if (!session) {
    return new NextResponse(null, {
      status: 302,
      headers: { Location: again ?? "/", "Set-Cookie": deleteSidCookie() },
    });
  }

  // JTI denylist 추가 (남은 access_token TTL 만큼). 세션은 이미 없어 새 refresh 가 시작될 수 없다.
  const remainingSec = Math.max(1, session.exp - Math.floor(Date.now() / 1000));
  await denyToken(session.jti, remainingSec);

  await recordSignOut(session.sub);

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

  if (again) {
    return new NextResponse(null, {
      status: 302,
      headers: { Location: again, "Set-Cookie": deleteSidCookie() },
    });
  }

  // RP-initiated logout — 주소는 발견 문서의 end_session_endpoint. post_logout_redirect_uri 는 전체 URL.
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
      console.error("[auth/logout] discovery failed; signing out locally only:", err);
      return null;
    });

  return new NextResponse(null, {
    status: 302,
    headers: { Location: endUrl ?? "/", "Set-Cookie": deleteSidCookie() },
  });
}
