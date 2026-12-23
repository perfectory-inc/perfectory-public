import { emitAuthEvent } from "@/lib/auth/internal-event";
import { env } from "@/lib/env";
import { refreshRefused, refreshTokens, revokeRefreshToken, type TokenResult } from "@/lib/oidc";
import { withLock } from "./single-flight";
import {
  deleteSession,
  denyToken,
  getSession,
  REFRESH_TTL_SEC,
  replaceSessionIfCurrent,
  type SessionData,
} from "./store";

/** 이 초 안에 끝나는 access token 은 이미 끝난 것으로 본다(중계 도중 만료 방지). */
export const ACCESS_TOKEN_SKEW_SEC = 30;

/** 발급자가 답하지 못해 지금은 갱신할 수 없다. 세션은 그대로라 다시 하면 된다. */
export class RefreshUnavailableError extends Error {
  override name = "RefreshUnavailableError";
}

const nowSec = () => Math.floor(Date.now() / 1000);

/**
 * 쓸 수 있는 세션을 돌려준다: access token 이 아직 살아 있으면 그대로, 끝났거나 곧 끝나면
 * 서버에서 refresh 해서. 발급자가 거절하면(refresh token 만료·폐기, 잠긴 계정) 세션을 지우고 `null`,
 * 발급자가 답하지 못하면 세션을 두고 `RefreshUnavailableError`.
 *
 * 브라우저는 refresh 를 부르지 않는다. 토큰을 쓰는 곳(API 중계)이 쓰기 직전에 부른다 —
 * BFF 가 토큰을 쥐고 있으니 갱신도 BFF 의 몫이다(W-4: 전에는 아무도 부르지 않아 만료된 토큰이 그대로 나갔다).
 */
export async function freshSession(sid: string, session: SessionData): Promise<SessionData | null> {
  if (session.exp > nowSec() + ACCESS_TOKEN_SKEW_SEC) return session;
  return refreshSessionTokens(sid);
}

/**
 * 세션 하나를 한 번만 refresh 한다(같은 sid 의 동시 요청은 잠금 하나를 기다려 갱신된 세션을 읽는다).
 * 옛 jti 는 남은 수명 동안 거부 목록에 둔다. API 가 401 로 거절한 토큰(`rejectedJti`)은 만료 전이라도 갱신한다.
 *
 * 발급자를 기다리는 동안 로그아웃이 세션을 가져가면(`takeSession`) 새 토큰은 세션에 쓰이지 않고
 * (`replaceSessionIfCurrent`), 새 jti 는 거부 목록에, 새 refresh token 은 발급자에서 폐기된다 —
 * 로그아웃 뒤에 살아남는 토큰이 없다(보안 감사 run-1 NV-19, W125).
 */
export async function refreshSessionTokens(
  sid: string,
  rejectedJti?: string,
): Promise<SessionData | null> {
  const isUsable = (session: SessionData, skewSec: number) =>
    session.jti !== rejectedJti && session.exp > nowSec() + skewSec;
  return withLock(
    `refresh:${sid}`,
    10,
    async () => {
      const current = await getSession(sid);
      if (!current) return null;
      // 잠금을 기다리는 동안 다른 요청이 이미 갱신했으면 그 결과를 쓴다.
      if (isUsable(current, ACCESS_TOKEN_SKEW_SEC)) return current;

      let next: TokenResult;
      try {
        next = await refreshTokens({
          issuer: env.ZITADEL_ISSUER,
          clientId: env.ZITADEL_CLIENT_ID,
          refresh_token: current.refresh_token,
        });
      } catch (error) {
        await emitAuthEvent("RefreshFailed", { user_sub: current.sub, jti: current.jti });
        if (!refreshRefused(error)) {
          if (isUsable(current, 0)) return current;
          throw new RefreshUnavailableError("token refresh failed", { cause: error });
        }
        // 잠금이 만료된 사이 다른 요청이 같은 refresh token 을 먼저 썼으면 그 세션을 쓴다.
        const latest = await getSession(sid);
        if (latest && latest.jti !== current.jti) return latest;
        // refresh token 이 끝났으면 세션도 끝낸다(좀비 세션 방지).
        await deleteSession(sid);
        return null;
      }

      const remainingSec = Math.max(1, current.exp - nowSec());
      await denyToken(current.jti, remainingSec);

      const refreshed: SessionData = {
        sub: next.sub,
        jti: next.jti,
        roles: next.roles,
        access_token: next.access_token,
        refresh_token: next.refresh_token,
        id_token: next.id_token,
        exp: nowSec() + next.expires_in,
      };
      if (!(await replaceSessionIfCurrent(sid, current.jti, refreshed, REFRESH_TTL_SEC))) {
        await discardMinted(next);
        // 로그아웃이 가져갔으면 null, 다른 요청이 먼저 바꿨으면 그 세션.
        return getSession(sid);
      }
      await emitAuthEvent("RefreshSucceeded", {
        user_sub: next.sub,
        prev_jti: current.jti,
        new_jti: next.jti,
        exp: refreshed.exp,
      });
      return refreshed;
    },
    {
      // 다른 요청이 잠금을 쥔 채 끝나지 않으면, 그사이 갱신된 세션이 있으면 그것을 쓴다.
      onLocked: async () => {
        const latest = await getSession(sid);
        if (!latest || isUsable(latest, 0)) return latest;
        throw new RefreshUnavailableError("another request is still refreshing");
      },
      // 잠금의 수명(10초)만큼 기다린다: 오래 둔 화면의 탭 여럿이 한꺼번에 깨어도 모두 새 토큰을 쓴다.
      maxRetries: 100,
      retryDelayMs: 100,
    },
  );
}

/** 세션에 쓰이지 못한 refresh 결과를 끝낸다: 새 jti 는 그 수명 동안 거부, 새 refresh token 은 폐기. */
async function discardMinted(minted: TokenResult): Promise<void> {
  await denyToken(minted.jti, Math.max(1, minted.expires_in));
  await revokeRefreshToken({
    issuer: env.ZITADEL_ISSUER,
    clientId: env.ZITADEL_CLIENT_ID,
    refresh_token: minted.refresh_token,
  }).catch((err: unknown) => {
    console.error("[session/refresh] revoking a refresh token minted after logout failed:", err);
  });
}
