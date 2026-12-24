/**
 * 한 사람을 모든 기기에서 로그아웃해요. server-only (BFF).
 *
 * 세션을 쥔 곳이 공짱 웹뿐이라 여기서 끝내요: Zitadel(4.23.2)은 자기 세션이 끝나도 refresh token 을 막지 않아요.
 */

import { NextResponse } from "next/server";
import { emitAuthEvent } from "@/lib/auth/internal-event";
import { env } from "@/lib/env";
import { buildEndSessionUrl, discoverAs, revokeRefreshToken } from "@/lib/oidc";
import { siteOrigin } from "@/lib/site-origin";
import { deleteSidCookie } from "./cookie";
import { denyToken, type SessionData, takeMemberSessions } from "./store";

/** `sub` 의 세션을 전부 지우고, 세션마다 남은 접근 토큰을 거부하고 refresh token 을 폐기해요. `current` 는 지금 세션이에요. */
export async function endMemberSessions(sub: string, current?: SessionData): Promise<void> {
  const now = Math.floor(Date.now() / 1000);
  const taken = await takeMemberSessions(sub);
  const sessions = current ? [current, ...taken.filter((s) => s.jti !== current.jti)] : taken;
  for (const each of sessions) {
    await denyToken(each.jti, Math.max(1, each.exp - now));
    if (each.refresh_token) {
      await revokeRefreshToken({
        issuer: env.ZITADEL_ISSUER,
        clientId: env.ZITADEL_CLIENT_ID,
        refresh_token: each.refresh_token,
      }).catch((err: unknown) => {
        console.error("[auth] refresh token revocation failed:", err);
      });
    }
  }
}

/** 지금 이 사람을 모든 기기에서 로그아웃하고, 화면이 옮겨 갈 로그인 서버의 로그아웃 주소를 답해요. */
export async function signOutEverywhere(session: SessionData): Promise<Response> {
  await endMemberSessions(session.sub, session);
  await emitAuthEvent("Logout", { user_sub: session.sub, jti: session.jti });
  const endUrl = await discoverAs(env.ZITADEL_ISSUER)
    .then((as) =>
      buildEndSessionUrl(as, {
        clientId: env.ZITADEL_CLIENT_ID,
        idTokenHint: session.id_token,
        postLogoutRedirectUri: `${siteOrigin()}/`,
      }),
    )
    .catch((err: unknown) => {
      console.error("[auth] discovery failed; signing out locally only:", err);
      return null;
    });
  return NextResponse.json(
    { url: endUrl ?? "/" },
    { headers: { "Set-Cookie": deleteSidCookie() } },
  );
}
