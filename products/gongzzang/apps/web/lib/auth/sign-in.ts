/**
 * 우리 로그인 화면(`/login?authRequest=`)의 단계: 웹 서버가 회원 서비스(Zitadel 의 로그인 클라이언트를 쥔 곳)의
 * `/v1/sign-in/<step>` 을 웹의 비밀로 불러요. server-only (BFF).
 */

import { headers } from "next/headers";
import { numberOf } from "@/lib/platform/request-number";
import { SERVICE_ORIGIN, sendAsWeb } from "@/lib/platform/server";
import { ROUTES } from "@/lib/routes";

export type SignInStep =
  | "options"
  | "password"
  | "password/new"
  | "identity"
  | "identity/finish"
  | "idp"
  | "idp/finish";

/** 회원 서비스의 답: 200 이면 `callback_url`·`idps`·`auth_url`, 아니면 `code`(gone·refused·wrong·locked·resting·resting_today·left·not_open·unavailable·internal). */
export type SignInAnswer = {
  readonly status: number;
  readonly body: {
    readonly callback_url?: string;
    readonly auth_url?: string;
    /** 이메일과 비밀번호를 정한 회원의 로그인. */
    readonly sub?: string;
    /** 이 회원이 들어온 브라우저라는 값. */
    readonly known_browser?: string;
    readonly idps?: readonly { readonly id: string; readonly name: string }[];
    readonly code?: string;
  };
};

export async function signInStep(
  step: SignInStep,
  body: Readonly<Record<string, unknown>>,
): Promise<SignInAnswer> {
  // 한 번만 보내요: 비밀번호나 기관의 토큰은 두 번 시도하지 않아요.
  const res = await sendAsWeb(`${SERVICE_ORIGIN.member}/v1/sign-in/${step}`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify(body),
  }).catch(async (err: unknown) => {
    const number = numberOf(await headers());
    console.error("[auth/sign-in] %s the member service did not answer:", number, err);
    return new Response(null, { status: 502 });
  });
  const json = (await res.json().catch(() => ({}))) as SignInAnswer["body"];
  return { status: res.status, body: json };
}

// The names a browser takes over https alone; a developer's own machine has none.
const secure = process.env.NODE_ENV === "production";
/** 회원이 들어왔던 브라우저의 값: 남이 그 이메일로 아무리 틀려도 이 브라우저는 막히지 않아요. 로그아웃해도 남아요. */
export const KNOWN_BROWSER_COOKIE_NAME = secure ? "__Secure-known-browser" : "known-browser";
/** 브라우저가 쿠키를 두는 가장 긴 기간(400일). */
const KNOWN_FOR_SEC = 400 * 24 * 60 * 60;

/** 답이 준 값을 이 브라우저에 둬요. */
export const knownBrowserCookie = ({ body }: SignInAnswer): string | undefined =>
  body.known_browser &&
  `${KNOWN_BROWSER_COOKIE_NAME}=${body.known_browser}; ${secure ? "Secure; " : ""}HttpOnly; SameSite=Strict; Path=/api/auth/; Max-Age=${KNOWN_FOR_SEC}`;

/** 200 이 아닌 답이 화면에 할 말. 회원 서비스에 닿지 못하면 코드 없이 502·503 이에요. */
export function failureOf(answer: SignInAnswer): string {
  const unreachable = answer.status === 502 || answer.status === 503;
  return answer.body.code ?? (unreachable ? "unavailable" : "internal");
}

/** 로그인 화면으로 돌아가는 상대 주소: 같은 로그인 요청에 무엇이 틀렸는지 붙여요. */
export function backToLogin(authRequest: string, error: string): string {
  const query = new URLSearchParams({ authRequest, error });
  return `${ROUTES.login}?${query.toString()}`;
}

/** 로그인을 처음부터 다시 하라는 화면으로: 브라우저가 여는 주소라 오류 문서 대신 화면이 말해요. */
export function startAgain(error: "gone" | "unavailable", returnTo?: string): Response {
  const query = new URLSearchParams({ error, ...(returnTo && { returnTo }) });
  return new Response(null, {
    status: 303,
    headers: { Location: `${ROUTES.login}?${query.toString()}` },
  });
}

/** 200 이면 Zitadel 의 callback 으로(로그인을 끝내 code 를 우리 `/api/auth/callback` 에 줘요), 아니면 화면으로. */
export function afterSignIn(authRequest: string, answer: SignInAnswer): Response {
  const location =
    answer.status === 200 && answer.body.callback_url
      ? answer.body.callback_url
      : backToLogin(authRequest, failureOf(answer));
  const known = knownBrowserCookie(answer);
  return new Response(null, {
    status: 303,
    headers: { Location: location, ...(known && { "Set-Cookie": known }) },
  });
}
