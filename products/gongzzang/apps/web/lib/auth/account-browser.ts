/**
 * 로그인하지 않은 사람의 본인인증을 그 브라우저에 묶어요: 시작할 때 이 서버가 값을 만들어 httpOnly 쿠키에만 두고,
 * 회원 서비스는 그 값을 낸 브라우저만 끝내게 해요. server-only (BFF).
 */

import { randomBytes } from "node:crypto";
import type { NextRequest } from "next/server";
import { ACCOUNT_BROWSER_COOKIE_NAME, deleteAccountBrowserCookie } from "@/lib/session/cookie";
import { type SignInAnswer, type SignInStep, signInStep } from "./sign-in";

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

/** 이메일과 비밀번호를 정했으니 이 브라우저의 본인인증은 끝나요. */
export const accountSet = (): Response =>
  new Response(null, { status: 204, headers: { "Set-Cookie": deleteAccountBrowserCookie() } });
