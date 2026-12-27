import type { NextRequest } from "next/server";
import { afterSignIn, backToLogin, signInStep } from "@/lib/auth/sign-in";

/** 소셜 로그인 기관에서 돌아옴: Zitadel 이 붙인 intent 의 id·token 으로 로그인을 끝내요(처음이면 가입이 열린 뒤에만 회원 조직에 만들어요). */
export async function GET(req: NextRequest) {
  const url = new URL(req.url);
  const authRequest = url.searchParams.get("authRequest") ?? "";
  const intentId = url.searchParams.get("id") ?? "";
  const intentToken = url.searchParams.get("token") ?? "";
  if (!authRequest || !intentId || !intentToken) {
    return new Response(null, {
      status: 303,
      headers: { Location: backToLogin(authRequest, "idp") },
    });
  }
  const answer = await signInStep("idp/finish", {
    auth_request: authRequest,
    intent_id: intentId,
    intent_token: intentToken,
  });
  return afterSignIn(authRequest, answer);
}
