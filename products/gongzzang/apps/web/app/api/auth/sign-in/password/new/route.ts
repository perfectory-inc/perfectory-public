import type { NextRequest } from "next/server";
import { accountSet, accountStep } from "@/lib/auth/account-browser";
import { recordSignOut } from "@/lib/auth/sign-out";
import { members } from "@/lib/session/members";

/** 본인인증한 사람이 로그인할 이메일과 비밀번호를 정하고, 앞서 들어와 있던 기기를 모두 로그아웃해요. */
export async function POST(req: NextRequest): Promise<Response> {
  const answer = await accountStep("password/new", req, ["proof", "email", "password"]);
  const { status, body } = answer;
  if (status !== 200 || !body.sub) return Response.json(body, { status });
  // Who was signed in nowhere signed out of nothing.
  if (await members.endAll(body.sub)) await recordSignOut(body.sub);
  return accountSet(answer);
}
