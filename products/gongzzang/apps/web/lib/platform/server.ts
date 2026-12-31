import { clientFor } from "@perfectory/platform";
import type { Service } from "@perfectory/platform/relay";
import { asked } from "@perfectory/web-session/again";
import { env } from "@/lib/env";
import { currentMember, type Member, members, renewed } from "@/lib/session/members";
import { streamOf } from "./body";
import { roleToken } from "./role-token";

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
  // The service is next door, and Next.js makes the answer small for the browser: it need not be done twice.
  headers.set("accept-encoding", "identity");
  if (token) headers.set("authorization", `Bearer ${token}`);
  const cut = new AbortController();
  const late = setTimeout(
    () => cut.abort(new DOMException("the service took too long", "TimeoutError")),
    TIMEOUT_MS,
  );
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
  if (isNews(answer)) clearTimeout(late);
  return answer;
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

/** Whether the service let no one in: it refused the caller, or could not tell who it is. No handler of it ran. */
async function notLetIn(answer: Response): Promise<boolean> {
  if (answer.status !== 401 && answer.status !== 503) return false;
  const said: { code?: string } | null = await answer
    .clone()
    .json()
    .catch(() => null);
  return said?.code === "signed_out" || said?.code === "sign_in_unavailable";
}

/**
 * Calls a step of signing in: the person has no token yet, so the service answers this web by the role it runs as.
 * shortcut: by its secret when the role is not taken, until the service has taken it for a day.
 */
export async function sendAsWeb(address: string, call: Call): Promise<Response> {
  const role = await roleToken();
  if (role) {
    const answer = await send(address, call, role);
    if (!(await notLetIn(answer))) return answer;
  }
  return send(address, call, env.FOUNDATION_PLATFORM_MEMBER_SIGN_IN_CALLER);
}

/** A page's client for what the member service answers anyone. */
export const openClient = () =>
  clientFor(SERVICE_ORIGIN.member, (address, init) => sendAsNobody(String(address), init as Call));

/** A page's client for the member service as the person who asked for the page, or null when nobody is signed in. */
export async function memberClient() {
  const who = await currentMember();
  if (!who) return null;
  return clientFor(SERVICE_ORIGIN.member, (address, init) =>
    sendAs(who, String(address), init as Call),
  );
}
