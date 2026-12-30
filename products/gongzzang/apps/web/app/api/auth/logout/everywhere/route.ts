import type { NextRequest } from "next/server";
import { problem } from "@/lib/http/problem";
import { signOutEverywhere } from "@/lib/session/everywhere";
import { members } from "@/lib/session/members";
import { fromOurSite } from "@/lib/site-origin";

/** 모든 기기에서 로그아웃. */
export async function POST(req: NextRequest): Promise<Response> {
  if (!fromOurSite(req)) {
    return problem({
      type: "auth/other-origin",
      title: "이 화면에서 할 수 없습니다.",
      status: 403,
    }).toResponse();
  }
  const cookie = req.cookies.get(members.cookieName)?.value;
  const session = await members.read(cookie);
  if (!cookie || !session) {
    return problem({
      type: "auth/no-session",
      title: "로그인이 필요합니다.",
      status: 401,
    }).toResponse();
  }
  return signOutEverywhere({ cookie, session });
}
