/**
 * 우리 로그인 화면(`/login?authRequest=`)의 단계: 웹 서버가 공짱 API 의 `/internal/sign-in/<step>` 을 shared secret
 * 으로 부르고, 공짱 API 가 회원 서비스(Zitadel 의 로그인 클라이언트를 쥔 곳)에 옮겨요. server-only (BFF).
 */

import { createServerApi } from "@/lib/api";
import { env } from "@/lib/env";
import { ROUTES } from "@/lib/routes";

export type SignInStep =
  | "options"
  | "password"
  | "password/new"
  | "terms"
  | "identity"
  | "identity/finish"
  | "idp"
  | "idp/finish";

/** 회원 서비스의 답: 200 이면 `callback_url`·`idps`·`auth_url`, 아니면 `code`(gone·refused·wrong·locked·resting·left·unavailable·internal). */
export type SignInAnswer = {
  readonly status: number;
  readonly body: {
    readonly callback_url?: string;
    readonly auth_url?: string;
    /** 이메일과 비밀번호를 정한 회원의 로그인. */
    readonly sub?: string;
    readonly idps?: readonly { readonly id: string; readonly name: string }[];
    readonly code?: string;
  };
};

export async function signInStep(
  step: SignInStep,
  body: Readonly<Record<string, unknown>>,
): Promise<SignInAnswer> {
  const res = await createServerApi().post(`internal/sign-in/${step}`, {
    headers: { "x-internal-auth": env.INTERNAL_AUTH_SECRET },
    json: body,
    cache: "no-store",
    throwHttpErrors: false,
  });
  const json = (await res.json().catch(() => ({}))) as SignInAnswer["body"];
  return { status: res.status, body: json };
}

/** 200 이 아닌 답이 화면에 할 말. 코드가 없는 답은 우리 API 의 것: 회원 서비스에 닿지 못하면 502·503 이에요. */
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
  return new Response(null, { status: 303, headers: { Location: location } });
}
