import type { NextRequest } from "next/server";
import { accountStep } from "@/lib/auth/account-browser";

/** 본인인증을 끝내고 그 사람의 계정을 찾아요. 동의한 판은 넘기지 않아요: 가입은 `sign-up` 에서만 해요. */
export async function POST(req: NextRequest): Promise<Response> {
  const { status, body } = await accountStep("identity/finish", req, ["identity_token"]);
  return Response.json(body, { status });
}
