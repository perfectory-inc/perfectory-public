import type { NextRequest } from "next/server";
import { accountStep } from "@/lib/auth/account-browser";

/** 본인인증을 끝내고 그 사람의 계정을 찾아요. 동의한 판을 내면 회원이 아닌 사람은 가입해요. */
export async function POST(req: NextRequest): Promise<Response> {
  const { status, body } = await accountStep("identity/finish", req, [
    "identity_token",
    "consents",
  ]);
  return Response.json(body, { status });
}
