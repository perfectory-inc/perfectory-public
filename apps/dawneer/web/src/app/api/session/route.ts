import { signedIn } from "../../../server/staff";

export async function GET(): Promise<Response> {
  const session = await signedIn();
  return Response.json(session, { status: session ? 200 : 401, headers: { "cache-control": "no-store" } });
}
