import { isIP } from "node:net";
import { settings } from "./settings";

/** How long a service may take to begin an answer. */
export const ANSWERS_WITHIN_MS = 15_000;

/** What a call to a service carries of who asks: their token, and the address Cloudflare says their browser is at. A
 * browser's own word for its address is not passed on. */
export function asStaff(request: Pick<Request, "headers">, token: string): Headers {
  const headers = new Headers({ authorization: `Bearer ${token}` });
  const address = request.headers.get("cf-connecting-ip") ?? "";
  if (isIP(address)) headers.set("x-staff-address", address);
  return headers;
}

/** Has the member service put a sign-in or a sign-out on the audit record. Nobody waits for it; one that is not written is
 * an error in the log, and the issuer's own events still hold the sign-in. */
export async function note(event: "sign_in" | "sign_out", request: Request, token: string): Promise<void> {
  const headers = asStaff(request, token);
  headers.set("content-type", "application/json");
  headers.set("idempotency-key", crypto.randomUUID());
  try {
    const answer = await fetch(`${settings().edge}/v1/staff/sessions`, {
      method: "POST",
      headers,
      body: JSON.stringify({ event }),
      signal: AbortSignal.timeout(ANSWERS_WITHIN_MS),
    });
    if (!answer.ok) throw new Error(`the member service answered ${answer.status}`);
  } catch (error) {
    console.error(`[session] a ${event} was not put on record:`, error);
  }
}
