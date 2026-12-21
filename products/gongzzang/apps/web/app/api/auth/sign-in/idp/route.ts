import type { NextRequest } from "next/server";
import { backToLogin, signInStep } from "@/lib/auth/sign-in";
import { env } from "@/lib/env";
import { API } from "@/lib/routes";

/**
 * 소셜 로그인 시작: 기관에서 돌아올 곳은 우리 웹뿐이에요(회원 서비스가 다시 확인해요).
 * shortcut: CSP form-action 이 Zitadel 만 허용해 기관 주소로의 303 은 막혀요, 소셜 키가 생겨 버튼을 켤 때 기관 주소를 더해요.
 */
export async function POST(req: NextRequest) {
  const form = await req.formData().catch(() => null);
  const authRequest = String(form?.get("authRequest") ?? "");
  const idpId = String(form?.get("idpId") ?? "");
  const origin = new URL(env.ZITADEL_REDIRECT_URI).origin;
  const done = new URL(API.auth.signInIdpDone, origin);
  done.searchParams.set("authRequest", authRequest);
  const failed = new URL(backToLogin(authRequest, "idp"), origin);
  const answer = await signInStep("idp", {
    auth_request: authRequest,
    idp_id: idpId,
    success_url: done.toString(),
    failure_url: failed.toString(),
  });
  const location =
    answer.status === 200 && answer.body.auth_url
      ? answer.body.auth_url
      : backToLogin(authRequest, answer.body.result ?? "unavailable");
  return new Response(null, { status: 303, headers: { Location: location } });
}
