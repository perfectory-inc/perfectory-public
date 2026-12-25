import { clientFor } from "@perfectory/platform";
import type { Service } from "@perfectory/platform/relay";
import { cookies } from "next/headers";
import { env } from "@/lib/env";
import { SID_COOKIE_NAME } from "@/lib/session/cookie";
import { freshSession, refreshSessionTokens } from "@/lib/session/refresh";
import { deleteSession, getSession, type SessionData } from "@/lib/session/store";
import { streamOf } from "./body";

/** Where the server calls each platform service. */
export const SERVICE_ORIGIN: Record<Service, string> = {
  listing: env.FOUNDATION_PLATFORM_LISTING_API_URL,
  member: env.FOUNDATION_PLATFORM_MEMBER_API_URL,
};

/** The longest one call takes: a claim asks the tax office more than once. */
const TIMEOUT_MS = 30_000;

type Call = Omit<RequestInit, "body"> & { body?: Uint8Array<ArrayBuffer> | BodyInit | null };

function send(address: string, { body, ...init }: Call, token?: string): Promise<Response> {
  const headers = new Headers(init.headers);
  if (token) headers.set("authorization", `Bearer ${token}`);
  return fetch(address, {
    ...init,
    headers,
    cache: "no-store",
    redirect: "manual",
    signal: AbortSignal.timeout(TIMEOUT_MS),
    ...(body instanceof Uint8Array ? { body: streamOf(body), duplex: "half" } : { body }),
  } as RequestInit);
}

/**
 * Calls a service as the session's member. A 401 means the service no longer takes that token though it has not
 * expired, so the call goes once more with a new one; refused again, the session ends, since it opens nothing.
 */
export async function sendAs(
  sid: string,
  session: SessionData,
  address: string,
  call: Call,
): Promise<Response> {
  const first = await send(address, call, session.access_token);
  if (first.status !== 401) return first;
  const renewed = await refreshSessionTokens(sid, session.jti);
  if (!renewed) return first;
  await first.body?.cancel();
  const second = await send(address, call, renewed.access_token);
  if (second.status === 401) await deleteSession(sid);
  return second;
}

export const sendAsNobody = (address: string, call: Call) => send(address, call);

/** Calls a step of signing in: the person has no token yet, so the service answers this web by its secret. */
export const sendAsWeb = (address: string, call: Call) =>
  send(address, call, env.FOUNDATION_PLATFORM_MEMBER_SIGN_IN_CALLER);

/** The session of this browser with a token that still has time, or null when it has none. */
export async function sessionOf(
  sid: string | undefined,
): Promise<{ sid: string; session: SessionData } | null> {
  const held = sid ? await getSession(sid) : null;
  const session = sid && held ? await freshSession(sid, held) : null;
  return sid && session ? { sid, session } : null;
}

/** A page's client for what the member service answers anyone. */
export const openClient = () =>
  clientFor(SERVICE_ORIGIN.member, (address, init) => sendAsNobody(String(address), init as Call));

/** A page's client for the member service as the person who asked for the page, or null when nobody is signed in. */
export async function memberClient() {
  const who = await sessionOf((await cookies()).get(SID_COOKIE_NAME)?.value);
  if (!who) return null;
  return clientFor(SERVICE_ORIGIN.member, (address, init) =>
    sendAs(who.sid, who.session, String(address), init as Call),
  );
}
