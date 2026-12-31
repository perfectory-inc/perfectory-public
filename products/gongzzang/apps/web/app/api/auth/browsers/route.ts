import { type NextRequest, NextResponse, userAgentFromString } from "next/server";
import type { SignedInBrowser } from "@/lib/auth/account";
import { recordSignOut } from "@/lib/auth/sign-out";
import { problem } from "@/lib/http/problem";
import { members } from "@/lib/session/members";

const refused = (type: string, title: string, status: 401 | 404) =>
  problem({ type, title, status }).toResponse();

async function asking(req: NextRequest) {
  const cookie = req.cookies.get(members.cookieName)?.value;
  const session = await members.read(cookie);
  return cookie && session ? { cookie, person: session.person } : null;
}

/** 내가 로그인해 있는 브라우저들. 마지막으로 쓴 것부터예요. */
export async function GET(req: NextRequest): Promise<Response> {
  const me = await asking(req);
  if (!me) return refused("auth/no-session", "로그인이 필요합니다.", 401);
  const browsers = await members.browsers(me.cookie, me.person);
  return NextResponse.json(
    browsers.map(({ id, browser, signedInAt, usedAt, here }): SignedInBrowser => {
      const { os, browser: named } = userAgentFromString(browser ?? undefined);
      return {
        id,
        system: os.name ?? null,
        browser: named.name ?? null,
        signed_in_at: signedInAt.toISOString(),
        used_at: usedAt.toISOString(),
        here,
      };
    }),
    { headers: { "cache-control": "no-store" } },
  );
}

/** 그중 하나(`?id=`)를 로그아웃해요. 그 브라우저는 다음 요청부터 로그인하지 않은 것이에요. */
export async function DELETE(req: NextRequest): Promise<Response> {
  const me = await asking(req);
  if (!me) return refused("auth/no-session", "로그인이 필요합니다.", 401);
  const ended = await members.endOne(me.person, req.nextUrl.searchParams.get("id") ?? "");
  if (!ended) return refused("auth/no-such-browser", "이미 로그아웃된 곳이에요.", 404);
  await recordSignOut(me.person);
  return new Response(null, { status: 204 });
}
