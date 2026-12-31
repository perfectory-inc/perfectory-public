import { finished } from "node:stream";
import type { ReadableStream as NodeStream } from "node:stream/web";
import { clientFor } from "@perfectory/platform";
import type { Service } from "@perfectory/platform/relay";
import { asked } from "@perfectory/web-session/again";
import { env } from "@/lib/env";
import { optionalSession } from "@/lib/session/current-session";
import { currentMember, type Member, members, renewed } from "@/lib/session/members";
import { streamOf } from "./body";

/** Where the server calls each platform service. */
export const SERVICE_ORIGIN: Record<Service, string> = {
  listing: env.FOUNDATION_PLATFORM_LISTING_API_URL,
  member: env.FOUNDATION_PLATFORM_MEMBER_API_URL,
};

/** The longest one call takes: a claim asks the tax office more than once. */
const TIMEOUT_MS = 30_000;

/** Whether the answer is news that comes for as long as someone listens; its service ends each after five minutes. */
export const isNews = (answer: Response) =>
  answer.headers.get("content-type")?.startsWith("text/event-stream") ?? false;

/** What says only that the stream is there. */
const STILL = /^event: still\ndata: \{\}\nid: \d+\n\n$/;

/** `news` for as long as the browser of `cookie` is signed in: each is let by as a read of its own would be. */
export const whileSignedIn = (cookie: string, news: ReadableStream<Uint8Array>) =>
  news.pipeThrough(
    new TransformStream<Uint8Array, Uint8Array>({
      async transform(piece, out) {
        if (STILL.test(new TextDecoder().decode(piece)) || (await members.read(cookie)))
          out.enqueue(piece);
        else out.terminate();
      },
    }),
  );

type Call = Omit<RequestInit, "body"> & { body?: Uint8Array<ArrayBuffer> | BodyInit | null };

async function send(address: string, { body, ...init }: Call, token?: string): Promise<Response> {
  const headers = new Headers(init.headers);
  if (token) headers.set("authorization", `Bearer ${token}`);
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
    if (answer.body && !isNews(answer)) finished(answer.body as NodeStream, inTime);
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

/** Calls a step of signing in: the person has no token yet, so the service answers this web by its secret. */
export const sendAsWeb = (address: string, call: Call) =>
  send(address, call, env.FOUNDATION_PLATFORM_MEMBER_SIGN_IN_CALLER);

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
