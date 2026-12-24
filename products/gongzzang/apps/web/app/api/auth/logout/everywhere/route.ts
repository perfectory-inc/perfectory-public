import type { NextRequest } from "next/server";
import { problem } from "@/lib/http/problem";
import { SID_COOKIE_NAME } from "@/lib/session/cookie";
import { signOutEverywhere } from "@/lib/session/everywhere";
import { getSession } from "@/lib/session/store";

/** 모든 기기에서 로그아웃. */
export async function POST(req: NextRequest): Promise<Response> {
  const sid = req.cookies.get(SID_COOKIE_NAME)?.value;
  const session = sid ? await getSession(sid) : null;
  if (!session) {
    return problem({
      type: "auth/no-session",
      title: "로그인이 필요합니다.",
      status: 401,
    }).toResponse();
  }
  return signOutEverywhere(session);
}
