import { RELAY_BASE } from "@perfectory/platform";
import { RELAYED } from "@perfectory/platform/relay";
import type { NextRequest } from "next/server";
import { clientAddress } from "@/lib/http/client-address";
import { tStatic } from "@/lib/i18n/static";
import { BodyRefused, inPlace, readWhole } from "@/lib/platform/body";
import { numberOf } from "@/lib/platform/request-number";
import { SERVICE_ORIGIN, sendAs, sendAsNobody } from "@/lib/platform/server";
import { checkRate } from "@/lib/ratelimit";
import { memberOf, members, SessionUnavailable } from "@/lib/session/members";
import { fromOurSite } from "@/lib/site-origin";

// The browser's one way to the platform services. `proxy.ts` does not run on this path: Next.js would hold every body a
// second time for it. What that file does for a page is done here, or is no matter for data.

// Leaving goes through /api/auth/withdraw alone, which also ends the person's sessions on every device.
const OPERATIONS = RELAYED.filter(({ operationId }) => operationId !== "leave").map(
  (operation) => ({
    ...operation,
    pattern: new URLPattern({
      pathname: `${RELAY_BASE}${operation.path.replace(/\{(\w+)\}/g, ":$1")}`,
    }),
  }),
);

const MB = 1024 * 1024;
const JSON_LIMIT = MB;
const FILE_LIMIT = 10 * MB;
const RATE = {
  read: { key: "api-proxy:authenticated-read", limit: 1200 },
  // Apart from the reads: a map dragged about may not use up what the panels ask with.
  tile: { key: "api-proxy:map-tile-read", limit: 720 },
  write: { key: "api-proxy:privileged-write", limit: 300 },
};

const PASSED_IN = ["accept", "content-type", "idempotency-key", "if-match"];
const PASSED_BACK = ["content-type", "content-disposition", "etag", "retry-after", "x-request-id"];

/** The answer is data, never a page: nothing in it may run, load or be framed. No browser keeps it either: WebKit does
 * not drop what it kept when a sign-out says `Clear-Site-Data`. */
const GUARD = {
  "cache-control": "private, no-store",
  "content-security-policy": "default-src 'none'; frame-ancestors 'none'",
};

const REFUSALS = {
  "not-relayed": [404, "routeNotAllowedTitle", "routeNotAllowedDetail"],
  "other-origin": [403, "routeNotAllowedTitle", "routeNotAllowedDetail"],
  "session-required": [401, "sessionRequiredTitle", "sessionRequiredDetail"],
  "too-many-requests": [429, "rateLimitedTitle", "retryLaterDetail"],
  "length-required": [411, "bodyRefusedTitle", "retryLaterDetail"],
  "body-broken": [400, "bodyRefusedTitle", "retryLaterDetail"],
  "body-too-large": [413, "bodyTooLargeTitle", "bodyTooLargeDetail"],
  "body-too-slow": [408, "bodyTooSlowTitle", "bodyTooSlowDetail"],
  "service-unavailable": [502, "backendUnavailableTitle", "retryLaterDetail"],
  "service-too-slow": [504, "backendUnavailableTitle", "retryLaterDetail"],
} as const;

type Refusal = keyof typeof REFUSALS;

class Refused extends Error {
  constructor(readonly code: Refusal) {
    super(code);
  }
}

/** Refuses in the services' own form, so a screen reads one `code` whoever refused. */
function refuse(code: Refusal, requestId: string): Response {
  const [status, title, detail] = REFUSALS[code];
  const headers = new Headers({
    ...GUARD,
    "content-type": "application/problem+json",
    "x-request-id": requestId,
  });
  if (status === 401) headers.set("set-cookie", members.signedOutCookie);
  const text = (key: string) => tStatic(`server.proxy.${key}`);
  return Response.json(
    { status, code, title: text(title), detail: text(detail) },
    { status, headers },
  );
}

function refusalOf(error: unknown): Refusal {
  if (error instanceof Refused) return error.code;
  if (error instanceof BodyRefused) return error.status === 408 ? "body-too-slow" : "body-broken";
  if (error instanceof DOMException && error.name === "TimeoutError") return "service-too-slow";
  return "service-unavailable";
}

const reads = (req: NextRequest) => req.method === "GET";

const rateOf = (req: NextRequest, operationId: string) => {
  if (!reads(req)) return RATE.write;
  return operationId === "listingTile" ? RATE.tile : RATE.read;
};

/** The operation asked for and who asks, once the table, the origin, the session and the rate all let it by. */
async function admit(req: NextRequest, pathname: string) {
  const operation = OPERATIONS.find(
    ({ method, pattern }) => method === req.method && pattern.test({ pathname }),
  );
  if (!operation) throw new Refused("not-relayed");
  if (!reads(req) && !fromOurSite(req)) throw new Refused("other-origin");
  const who = await memberOf(req.cookies.get(members.cookieName)?.value);
  if (!who && operation.signedIn) throw new Refused("session-required");
  const { key, limit } = rateOf(req, operation.operationId);
  const subject = who?.session.person ?? clientAddress(req.headers);
  const { allowed } = await checkRate(`${key}:${subject}`, limit, 60, req.headers);
  if (!allowed) throw new Refused("too-many-requests");
  return { operation, who, subject };
}

type Body = Uint8Array<ArrayBuffer> | null;

/** Hands `pass` the request's body. A large one is not read before it has a place, which it keeps until answered. */
async function withBody(
  req: NextRequest,
  subject: string,
  pass: (body: Body) => Promise<Response>,
) {
  const stream = req.body;
  if (req.headers.has("transfer-encoding")) {
    // The tunnel over HTTP/2 may put this on a write without a body too; one byte in it is refused.
    if (stream)
      await readWhole(stream, 0).catch(() => {
        throw new Refused("length-required");
      });
    return pass(null);
  }
  const size = Number(req.headers.get("content-length") ?? 0);
  if (reads(req) || !stream || size === 0) return pass(null);
  const json = req.headers.get("content-type")?.startsWith("application/json") ?? true;
  if (!(size <= (json ? JSON_LIMIT : FILE_LIMIT))) throw new Refused("body-too-large");
  const receive = async () => pass(await readWhole(stream, size));
  return size > MB ? inPlace(subject, req.signal, receive) : receive();
}

function copied(from: Headers, names: readonly string[], to: Record<string, string>): Headers {
  const headers = new Headers(to);
  for (const name of names) {
    const value = from.get(name);
    if (value) headers.set(name, value);
  }
  return headers;
}

async function relay(req: NextRequest): Promise<Response> {
  const requestId = numberOf(req.headers);
  const { pathname, search } = new URL(req.url);
  try {
    const { operation, who, subject } = await admit(req, pathname);
    // The pattern matched this very text, already resolved as a URL, so no other operation is reached.
    const address = SERVICE_ORIGIN[operation.service] + pathname.slice(RELAY_BASE.length) + search;
    const headers = copied(req.headers, PASSED_IN, { "x-request-id": requestId });
    return await withBody(req, subject, async (body) => {
      const call = { method: req.method, headers, body };
      const answer = who ? await sendAs(who, address, call) : await sendAsNobody(address, call);
      return new Response(answer.body, {
        status: answer.status,
        headers: copied(answer.headers, PASSED_BACK, { ...GUARD, "x-request-id": requestId }),
      });
    });
  } catch (error) {
    const code = refusalOf(error);
    if (code === "service-unavailable" && !(error instanceof SessionUnavailable))
      console.error("[relay]", requestId, error);
    // No service has a line of this one, and a person may ask about it by its number.
    else if (REFUSALS[code][0] >= 500) console.warn("[relay]", requestId, code);
    return refuse(code, requestId);
  }
}

const TYPING = new URLPattern({ pathname: `${RELAY_BASE}/v1/me/conversations/:id/typing` });
/** How many of them one server passes on at once: with 500 people typing, the reads beside them stay quick at this many. */
const TYPING_AT_ONCE = 5;
let typing = 0;

/** That someone is typing goes first when the server is busy, before their session is read: messages and reads need the room. */
async function write(req: NextRequest): Promise<Response> {
  if (!TYPING.test({ pathname: new URL(req.url).pathname })) return relay(req);
  if (typing >= TYPING_AT_ONCE) return new Response(null, { status: 204, headers: GUARD });
  typing += 1;
  try {
    return await relay(req);
  } finally {
    typing -= 1;
  }
}

export { relay as DELETE, relay as GET, relay as PATCH, relay as PUT, write as POST };
