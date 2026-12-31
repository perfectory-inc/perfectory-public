/**
 * 로그인하지 않은 사람의 본인인증을 그 브라우저에 묶어요: 시작할 때 이 서버가 값을 만들어 httpOnly 쿠키에만 두고,
 * 회원 서비스는 그 값을 낸 브라우저만 끝내게 해요. server-only (BFF).
 */

import { randomBytes } from "node:crypto";
import type { NextRequest } from "next/server";
import { knownBrowserCookie, type SignInAnswer, type SignInStep, signInStep } from "./sign-in";

// The names a browser takes over https alone; a developer's own machine has none.
const secure = process.env.NODE_ENV === "production";
export const ACCOUNT_BROWSER_COOKIE_NAME = secure ? "__Secure-account-browser" : "account-browser";

/** 본인인증 10분에 이메일과 비밀번호를 정하는 10분(초). 회원 서비스가 두 시간을 따로 재요. */
const TTL_SEC = 1200;

export const accountBrowserCookie = (browser: string, seconds = TTL_SEC): string =>
  `${ACCOUNT_BROWSER_COOKIE_NAME}=${browser}; ${secure ? "Secure; " : ""}HttpOnly; SameSite=Strict; Path=/api/auth/; Max-Age=${seconds}`;

export const newBrowser = (): string => randomBytes(32).toString("base64url");

/** 화면이 보낸 `fields` 만 이 브라우저의 값과 함께 넘겨요. 시작하지 않은 브라우저는 다시 인증해야 해요. */
export async function accountStep(
  step: SignInStep,
  req: NextRequest,
  fields: readonly string[],
): Promise<SignInAnswer> {
  const browser = req.cookies.get(ACCOUNT_BROWSER_COOKIE_NAME)?.value;
  if (!browser) return { status: 422, body: { code: "identity_refused" } };
  const sent = (await req.json().catch(() => null)) as Record<string, unknown> | null;
  const picked = Object.fromEntries(fields.map((field) => [field, sent?.[field]]));
  return signInStep(step, { ...picked, browser });
}

/** 이메일과 비밀번호를 정했으니 이 브라우저의 본인인증은 끝나고, 이제 이 회원의 브라우저예요. */
export function accountSet(answer: SignInAnswer): Response {
  const headers = new Headers({ "Set-Cookie": accountBrowserCookie("", 0) });
  const known = knownBrowserCookie(answer);
  if (known) headers.append("Set-Cookie", known);
  return new Response(null, { status: 204, headers });
}
