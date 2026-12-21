import type { NextRequest } from "next/server";
import { afterSignIn, backToLogin, signInStep } from "@/lib/auth/sign-in";

/** 아이디·비밀번호 로그인(비밀번호를 가진 시험 회원). 회원 서비스가 회원 조직의 사람인지, 회원 앱의 요청인지 봐요. */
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
  });
  return afterSignIn(authRequest, answer);
}
