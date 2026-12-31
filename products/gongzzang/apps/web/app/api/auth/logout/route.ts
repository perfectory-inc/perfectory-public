import type { NextRequest } from "next/server";
import { recordSignOut } from "@/lib/auth/sign-out";
import { ROUTES } from "@/lib/routes";
import { FORGETS } from "@/lib/session/everywhere";
import { members } from "@/lib/session/members";
import { sanitizeReturnTo } from "@/lib/url";

/** `returnTo` 가 있으면 다른 계정으로 바로 다시 로그인하고 그리로 가요. */
async function loginAgain(req: NextRequest): Promise<string | null> {
  const returnTo = (await req.formData().catch(() => null))?.get("returnTo");
  if (typeof returnTo !== "string") return null;
  return `${ROUTES.login}?${new URLSearchParams({ returnTo: sanitizeReturnTo(returnTo) })}`;
}

/** 이 브라우저와 로그인 서버에서 로그아웃하고 첫 화면으로 옮겨요. 로그인 서버가 못 끝냈으면 그쪽 로그아웃 화면으로 가요. */
export async function POST(req: NextRequest) {
  const again = await loginAgain(req);
  const { session, location, cookies } = await members.end(
    req.cookies.get(members.cookieName)?.value,
  );
  if (session) await recordSignOut(session.person);
  const headers = new Headers({ ...FORGETS, Location: again ?? location ?? "/" });
  for (const cookie of cookies) headers.append("Set-Cookie", cookie);
  return new Response(null, { status: 302, headers });
}
