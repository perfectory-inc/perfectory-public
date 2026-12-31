import { after, type NextRequest } from "next/server";
import { note } from "../../../server/services";
import { staff } from "../../../server/staff";

export async function POST(request: NextRequest): Promise<Response> {
  const cookie = request.cookies.get(staff().cookieName)?.value;
  const session = await staff().read(cookie);
  const headers = new Headers({ "cache-control": "no-store" });
  if (!session) return Response.json({ end_session_url: null }, { status: 401, headers });
  if (!staff().isOwnWrite(request, session)) return Response.json({ end_session_url: null }, { status: 403, headers });
  const opened = await staff().open(cookie);
  if (opened.state === "open") after(note("sign_out", request, opened.session.accessToken));
  const { location, cookies } = await staff().end(cookie);
  for (const each of cookies) headers.append("set-cookie", each);
  // What a service let the browser keep, such as a conversation's photos, is not the next person's to open.
  headers.set("clear-site-data", '"cache"');
  return Response.json({ end_session_url: location }, { headers });
}
