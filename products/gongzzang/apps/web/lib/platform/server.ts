import { finished } from "node:stream";
import type { ReadableStream as NodeStream } from "node:stream/web";
import { clientFor } from "@perfectory/platform";
import type { Service } from "@perfectory/platform/relay";
import { asked } from "@perfectory/web-session/again";
import { REQUEST_ID } from "@perfectory/web-session/request-id";
import { headers as askedWith } from "next/headers";
import { env } from "@/lib/env";
import { optionalSession } from "@/lib/session/current-session";
import { currentMember, type Member, members, renewed } from "@/lib/session/members";
import { streamOf } from "./body";
import { numberOf } from "./request-number";
import { roleToken } from "./role-token";

/** Where the server calls each platform service. */
export const SERVICE_ORIGIN: Record<Service, string> = {
  listing: env.FOUNDATION_PLATFORM_LISTING_API_URL,
  member: env.FOUNDATION_PLATFORM_MEMBER_API_URL,
};

/** The longest one call takes: a claim asks the tax office more than once. */
const TIMEOUT_MS = 30_000;

type Call = Omit<RequestInit, "body"> & { body?: Uint8Array<ArrayBuffer> | BodyInit | null };

async function send(address: string, { body, ...init }: Call, token?: string): Promise<Response> {
  const headers = new Headers(init.headers);
  // The service is next door, and Next.js makes the answer small for the browser: it need not be done twice.
  headers.set("accept-encoding", "identity");
  if (token) headers.set("authorization", `Bearer ${token}`);
  // The relay has set its own; a page and a step of signing in go by the request they answer.
  if (!headers.has(REQUEST_ID)) headers.set(REQUEST_ID, numberOf(await askedWith()));
  // Both tries together.
  const cut = new AbortController();
  const late = setTimeout(
    () => cut.abort(new DOMException("the service took too long", "TimeoutError")),
    TIMEOUT_MS,
  );
  // Left to run out, the timer would hold the page that asked and the body it sent for all that while.
  const inTime = () => clearTimeout(late);
  try {
    const answer = await asked(headers, () =>
      fetch(address, {
        ...init,
        headers,
        cache: "no-store",
        redirect: "manual",
        signal: cut.signal,
        ...(body instanceof Uint8Array ? { body: streamOf(body), duplex: "half" } : { body }),
      } as RequestInit),
    );
    if (answer.body) finished(answer.body as NodeStream, inTime);
    else inTime();
    return answer;
  } catch (error) {
    inTime();
    throw error;
  }
}

/**
 * Calls a service as the session's member. A 401 means the service no longer takes that token though it has not
 * expired, so the call goes once more with a new one; refused again, the session ends, since it opens nothing.
 */
export async function sendAs(member: Member, address: string, call: Call): Promise<Response> {
  const first = await send(address, call, member.session.accessToken);
  if (first.status !== 401) return first;
  const again = await renewed(member);
  if (!again) return first;
  await first.body?.cancel();
  const second = await send(address, call, again.session.accessToken);
  if (second.status === 401) await members.end(member.cookie);
  return second;
}

export const sendAsNobody = (address: string, call: Call) => send(address, call);

/** Calls a step of signing in: the person has no token yet, so the service answers this web by the role it runs as. */
export const sendAsWeb = async (address: string, call: Call): Promise<Response> =>
  send(address, call, await roleToken());

/** A page's client for what the member service answers anyone. */
export const openClient = () =>
  clientFor(SERVICE_ORIGIN.member, (address, init) => sendAsNobody(String(address), init as Call));

/** A page's client for the listing service as the person who asked for the page, or as nobody when none is signed in. */
export async function listingClient() {
  const who = await optionalSession();
  return clientFor(SERVICE_ORIGIN.listing, (address, init) =>
    who ? sendAs(who, String(address), init as Call) : sendAsNobody(String(address), init as Call),
  );
}

/** A page's client for the member service as the person who asked for the page, or null when nobody is signed in. */
export async function memberClient() {
  const who = await currentMember();
  if (!who) return null;
  return clientFor(SERVICE_ORIGIN.member, (address, init) =>
    sendAs(who, String(address), init as Call),
  );
}
