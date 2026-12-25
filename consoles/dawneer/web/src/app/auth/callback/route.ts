import { after, type NextRequest } from "next/server";
import { leave, sent } from "../../../server/signIn";
import { note } from "../../../server/services";
import { staff } from "../../../server/staff";

export async function GET(request: NextRequest): Promise<Response> {
  const done = await staff().finishSignIn(request);
  if (done.outcome === "ask-again") return leave(done.returnTo, done.cookies);
  if (done.outcome !== "signed-in") return sent("/sign-in-failed", done.cookies);
  after(note("sign_in", request, done.session.accessToken));
  return sent(done.returnTo, done.cookies);
}
