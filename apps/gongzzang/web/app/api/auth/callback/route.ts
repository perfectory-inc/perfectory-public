import type { NextRequest } from "next/server";
import { startAgain } from "@/lib/auth/sign-in";
import { members } from "@/lib/session/members";
import { sanitizeReturnTo } from "@/lib/url";

export async function GET(req: NextRequest) {
  const done = await members.finishSignIn(req);
  const answer =
    done.outcome === "signed-in"
      ? new Response(null, { status: 302, headers: { Location: sanitizeReturnTo(done.returnTo) } })
      : done.outcome === "gone"
        ? startAgain("gone")
        : startAgain("unavailable", done.returnTo);
  for (const cookie of done.cookies) answer.headers.append("Set-Cookie", cookie);
  return answer;
}
