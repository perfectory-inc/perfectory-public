import { timingSafeEqual } from "node:crypto";
import { type NextRequest, NextResponse } from "next/server";
import { emitAuthEvent } from "@/lib/auth/internal-event";
import { startAgain } from "@/lib/auth/sign-in";
import { env } from "@/lib/env";
import { exchangeCode, type TokenResult } from "@/lib/oidc";
import {
  AUTH_STATE_COOKIE_NAME,
  deleteAuthStateCookie,
  setSidCookie,
  unsealAuthState,
} from "@/lib/session/cookie";
import { createSession, REFRESH_TTL_SEC } from "@/lib/session/store";
import { sanitizeReturnTo } from "@/lib/url";

export async function GET(req: NextRequest) {
  const url = new URL(req.url);
  const code = url.searchParams.get("code");
  const state = url.searchParams.get("state");
  const authStateCookie = req.cookies.get(AUTH_STATE_COOKIE_NAME)?.value;

  if (!code || !state || !authStateCookie) {
    return startAgain("gone");
  }

  // C2: 봉인을 연다(iron-session) — 변조·만료·모양이 틀리면 null.
  const authStatePayload = await unsealAuthState(authStateCookie);
  if (!authStatePayload) {
    return startAgain("gone");
  }

  // I1: timing-safe state comparison (timing attack prevention)
  const a = Buffer.from(authStatePayload.state, "utf-8");
  const b = Buffer.from(state, "utf-8");
  if (a.length !== b.length || !timingSafeEqual(a, b)) {
    return startAgain("gone", authStatePayload.return_to);
  }

  let tokens: TokenResult;
  try {
    tokens = await exchangeCode({
      issuer: env.ZITADEL_ISSUER,
      clientId: env.ZITADEL_CLIENT_ID,
      redirectUri: env.ZITADEL_REDIRECT_URI,
      callbackUrl: new URL(req.url),
      expectedState: authStatePayload.state,
      code_verifier: authStatePayload.code_verifier,
      expectedNonce: authStatePayload.nonce,
    });
  } catch (err) {
    console.error("[auth/callback] exchangeCode failed:", err);
    return startAgain("unavailable", authStatePayload.return_to);
  }

  const exp = Math.floor(Date.now() / 1000) + tokens.expires_in;
  const sid = await createSession(
    {
      sub: tokens.sub,
      jti: tokens.jti,
      roles: tokens.roles,
      access_token: tokens.access_token,
      refresh_token: tokens.refresh_token,
      id_token: tokens.id_token,
      exp,
    },
    REFRESH_TTL_SEC,
  );

  await emitAuthEvent("Login", {
    user_sub: tokens.sub,
    jti: tokens.jti,
    exp,
  }).catch(() => undefined);

  // C1: sanitize return_to before redirect (open redirect prevention — second line of defense)
  const redirectTo = sanitizeReturnTo(authStatePayload.return_to);

  return new NextResponse(null, {
    status: 302,
    headers: [
      ["Location", redirectTo],
      ["Set-Cookie", setSidCookie(sid, REFRESH_TTL_SEC)],
      ["Set-Cookie", deleteAuthStateCookie()],
    ],
  });
}

// emitAuthEvent — apps/web/lib/auth/internal-event.ts SSOT helper 사용 (audit 2026-05-08).
