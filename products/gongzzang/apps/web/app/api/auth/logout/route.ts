import type { NextRequest } from "next/server";
import { recordSignOut } from "@/lib/auth/sign-out";
import { members } from "@/lib/session/members";

/** 이 브라우저에서 로그아웃하고, 로그인 서버의 로그아웃 주소로 옮겨요. */
export async function POST(req: NextRequest) {
  const { session, location, cookies } = await members.end(
    req.cookies.get(members.cookieName)?.value,
  );
  if (session) await recordSignOut(session.person);
  const headers = new Headers({ Location: location ?? "/" });
  for (const cookie of cookies) headers.append("Set-Cookie", cookie);
  return new Response(null, { status: 302, headers });
}

export async function GET(req: NextRequest) {
  return POST(req);
}
