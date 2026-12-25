import type { NextRequest } from "next/server";
import { startAgain } from "@/lib/auth/sign-in";
import { members } from "@/lib/session/members";
import { sanitizeReturnTo } from "@/lib/url";

export async function POST(req: NextRequest) {
  const formData = await req.formData().catch(() => null);
  // same-origin path only (open redirect prevention)
  const returnTo = sanitizeReturnTo(formData?.get("returnTo") as string | null);
  const started = await members.startSignIn({ returnTo }).catch((err: unknown) => {
    console.error("[auth/login] the sign-in could not start:", err);
    return null;
  });
  if (!started) return startAgain("unavailable", returnTo);
  const headers = new Headers({ Location: started.location });
  for (const cookie of started.cookies) headers.append("Set-Cookie", cookie);
  return new Response(null, { status: 302, headers });
}

// GET 은 두지 않는다: <img src="/api/auth/login"> 으로 로그인을 시작시키지 못하게.
// 로그인 버튼은 반드시 <form action="/api/auth/login" method="POST"> 사용.
