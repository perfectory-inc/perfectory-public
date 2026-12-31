import { randomBytes } from "node:crypto";
import { type NextRequest, NextResponse } from "next/server";
import { settings } from "./server/settings";

/** The two styles React Aria (1.23.0) writes into the page itself, each allowed by its own text alone: a pressable's
 * touch action, and an open dialog's scrolling on an iPhone. */
const LIBRARY_STYLES =
  "'sha256-38RhXrc7EdReTKsOm23ZPOCUgniTUUcjky8QOOrQx6o=' 'sha256-gYiS/BvZvRcK27JIXTuwhZ3hs2+VJ1X+2gUlE+farlg='";

/** A page's content policy: this server alone, its scripts by this request's nonce, and the pictures of members'
 * documents from where they are kept, of listings from the API's edge or, not sent yet, from the page itself. A worker of its own reads an iPhone's. Next
 * reads the nonce from the request's own policy. */
export function proxy(request: NextRequest) {
  const nonce = randomBytes(16).toString("base64");
  const policy = [
    "default-src 'self'",
    `script-src 'self' 'nonce-${nonce}'`,
    `style-src 'self' ${LIBRARY_STYLES}`,
    `img-src 'self' blob: ${settings().documentOrigin} ${settings().photoOrigin}`,
    "worker-src 'self' blob:",
    "frame-ancestors 'none'",
    "base-uri 'none'",
    "form-action 'self'",
  ].join("; ");
  const headers = new Headers(request.headers);
  headers.set("content-security-policy", policy);
  const answer = NextResponse.next({ request: { headers } });
  answer.headers.set("content-security-policy", policy);
  return answer;
}

// Not in front of the relay: Next would hold each body once more for it.
export const config = { matcher: ["/((?!_next/static|api/).*)"] };
