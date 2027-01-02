import type { NextRequest } from "next/server";
import {
  afterSignIn,
  backToLogin,
  KNOWN_BROWSER_COOKIE_NAME,
  signInStep,
} from "@/lib/auth/sign-in";

/** 이메일(아이디)·비밀번호 로그인. 회원 서비스가 회원 조직의 사람인지, 회원 앱의 요청인지 봐요. */
export async function POST(req: NextRequest) {
  const form = await req.formData().catch(() => null);
  const authRequest = String(form?.get("authRequest") ?? "");
  const loginName = String(form?.get("loginName") ?? "").trim();
  const password = String(form?.get("password") ?? "");
  if (!authRequest || !loginName || !password) {
    return new Response(null, {
      status: 303,
      headers: { Location: backToLogin(authRequest, "wrong") },
    });
  }
  const answer = await signInStep("password", {
    auth_request: authRequest,
    login_name: loginName,
    password,
    known_browser: req.cookies.get(KNOWN_BROWSER_COOKIE_NAME)?.value,
  });
  return afterSignIn(authRequest, answer);
}
