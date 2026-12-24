import { newBrowser } from "@/lib/auth/account-browser";
import { signInStep } from "@/lib/auth/sign-in";
import { setAccountBrowserCookie } from "@/lib/session/cookie";

/** 로그인하지 않은 사람의 본인인증을 시작하고, 이 브라우저만 끝낼 수 있게 값을 쿠키에 둬요. */
export async function POST(req: Request): Promise<Response> {
  const sent = (await req.json().catch(() => null)) as { return_url?: unknown } | null;
  const browser = newBrowser();
  const { status, body } = await signInStep("identity", { return_url: sent?.return_url, browser });
  const headers = status === 201 ? { "Set-Cookie": setAccountBrowserCookie(browser) } : undefined;
  return Response.json(body, { status, headers });
}
