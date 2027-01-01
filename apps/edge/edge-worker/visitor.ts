// Who a request to an edge Worker stands for, and whether that visitor's allowance is spent (r2-connections.contract.json
// visitor_rate_limit, W139b). Shared by the tile and by-PNU Workers.
import contract from "../../../config/r2-connections.contract.json";
import { visitorAddress, visitorKey } from "./visitor-address.mjs";

const policy = contract.visitor_rate_limit;

export interface VisitorRateLimit {
  limit(options: { key: string }): Promise<{ success: boolean }>;
}

// Both sides hashed so the comparison runs over equal lengths whatever was sent, every byte compared (as the map-edit
// gateway's sameToken).
async function sameToken(sent: string, token: string): Promise<boolean> {
  const encoder = new TextEncoder();
  const [a, b] = await Promise.all([sent, token].map((text) => crypto.subtle.digest("SHA-256", encoder.encode(text))));
  const [left, right] = [new Uint8Array(a as ArrayBuffer), new Uint8Array(b as ArrayBuffer)];
  let difference = 0;
  for (let index = 0; index < left.length; index += 1) difference |= (left[index] ?? 0) ^ (right[index] ?? 0);
  return difference === 0;
}

/// Whether the visitor has spent this period's allowance. A Worker without the binding (a local test runtime) counts
/// nothing; the Wrangler renderers give every live and preview Worker one. Our load test's token skips the count.
export async function visitorSpent(request: Request, limiter: unknown, token: unknown): Promise<boolean> {
  if (typeof limiter !== "object" || limiter === null || typeof (limiter as VisitorRateLimit).limit !== "function") {
    return false;
  }
  const sent = request.headers.get(policy.load_token_header);
  if (sent !== null && typeof token === "string" && token !== "" && (await sameToken(sent, token))) return false;
  const address = visitorAddress(request, policy);
  if (address === null) return false;
  const { success } = await (limiter as VisitorRateLimit).limit({ key: visitorKey(address, policy) });
  return !success;
}

/// The answer to a spent visitor: try again after one period, never cached by the front door or a browser.
export function tooManyRequests(headers: Headers): Response {
  headers.set("Cache-Control", "no-store");
  headers.set("Retry-After", String(policy.period_seconds));
  return new Response(null, { status: 429, headers });
}

export const visitorRateLimitBinding: string = policy.binding;
