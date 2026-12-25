// Who a request to an edge Worker stands for, and whether that visitor's allowance is spent (r2-connections.contract.json
// visitor_rate_limit, W139b). Shared by the tile and by-PNU Workers.
import contract from "../../../config/r2-connections.contract.json";

const policy = contract.visitor_rate_limit;

export interface VisitorRateLimit {
  limit(options: { key: string }): Promise<{ success: boolean }>;
}

/// The visitor's address: the one the front door served when the request came from Amazon's network (the header
/// CloudFront adds, `ip:port`; `request.cf.asn` is Cloudflare's and no client sets it), else the address that connected.
/// That trusts any sender inside AWS (visitor_rate_limit.viewer_address_reason).
export function visitorAddress(request: Request): string | null {
  const asn = (request as unknown as { cf?: { asn?: unknown } }).cf?.asn;
  const viewer = request.headers.get(policy.viewer_address_header);
  if (viewer !== null && asn === policy.viewer_address_asn) {
    const port = viewer.lastIndexOf(":");
    const address = port > 0 ? viewer.slice(0, port) : "";
    if (isAddress(address)) return address;
  }
  return request.headers.get("CF-Connecting-IP");
}

/// An IPv4 address in dotted quads, or an IPv6 address in hex groups (CloudFront writes IPv6 unbracketed).
function isAddress(text: string): boolean {
  if (/^(25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)(\.(25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)){3}$/.test(text)) return true;
  return text.includes(":") && text.length <= 45 && /^[0-9a-fA-F:.]+$/.test(text) && text.split("::").length <= 2;
}

/// The counter a visitor's requests share: an IPv4 address whole, an IPv6 address by its subscriber prefix.
export function visitorKey(address: string): string {
  if (!address.includes(":")) return address;
  const [head = "", tail = ""] = address.toLowerCase().replace(/^\[|\]$/g, "").split("::");
  const left = head === "" ? [] : head.split(":");
  const right = tail === "" ? [] : tail.split(":");
  const groups = address.includes("::") ? [...left, ...new Array(Math.max(0, 8 - left.length - right.length)).fill("0"), ...right] : left;
  const kept = groups.slice(0, policy.ipv6_prefix_bits / 16).map((group) => group.replace(/^0+(?=.)/, ""));
  return `${kept.join(":")}::/${policy.ipv6_prefix_bits}`;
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
  const address = visitorAddress(request);
  if (address === null) return false;
  const { success } = await (limiter as VisitorRateLimit).limit({ key: visitorKey(address) });
  return !success;
}

/// The answer to a spent visitor: try again after one period, never cached by the front door or a browser.
export function tooManyRequests(headers: Headers): Response {
  headers.set("Cache-Control", "no-store");
  headers.set("Retry-After", String(policy.period_seconds));
  return new Response(null, { status: 429, headers });
}

export const visitorRateLimitBinding: string = policy.binding;
