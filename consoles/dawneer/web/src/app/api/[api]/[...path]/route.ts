import type { Opened } from "@perfectory/web-session";
import { asked } from "@perfectory/web-session/again";
import type { NextRequest } from "next/server";
import { addressOf } from "../../../../server/relay";
import { ANSWERS_WITHIN_MS, asStaff } from "../../../../server/services";
import { forgetting } from "../../../../server/signIn";
import { staff } from "../../../../server/staff";

/** The largest body relayed: a decision is a few hundred bytes. */
const BODY_LIMIT = 64 * 1024;
/** A photo is handed on as it comes, never held: a few at once would fill this server's memory. The most the member
 * service takes, and how long one may take to come and be answered. */
const PHOTO_LIMIT = 10 * 1024 * 1024;
const PHOTO_WITHIN_MS = 60_000;
const PHOTO = /^staff\/conversations\/[^/]+\/photos$/;
const PASSED_IN = ["content-type", "if-match", "if-none-match", "idempotency-key"];
/** How long an answer may be kept, and by what it is asked again, is its service's to say. One that says nothing is not kept. */
const PASSED_OUT = ["content-type", "cache-control", "etag"];

/** After these a person is signed out of every browser. Roles need no such thing: each request goes by what they are now. */
const ENDS_SESSIONS = /^staff-accounts\/(\d+)\/(deactivate|password-link)$/;

const refuse = (status: number, error: string) =>
  Response.json({ error }, { status, headers: { "cache-control": "no-store" } });

const CLOSED = {
  "signed-out": () => forgetting(refuse(401, "로그인이 끝났습니다. 다시 로그인하세요.")),
  "no-role": () => refuse(403, "이 계정에는 권한이 없습니다. 관리자에게 권한을 받으세요."),
  unavailable: () => refuse(503, "로그인을 확인하지 못했습니다. 잠시 뒤 다시 하세요."),
} satisfies Record<Exclude<Opened["state"], "open">, () => Response>;

/** The body, or undefined when it is too large. */
async function bodyOf(request: Request): Promise<Buffer<ArrayBuffer> | undefined> {
  const parts: Uint8Array[] = [];
  let size = 0;
  for await (const part of request.body ?? []) {
    size += part.byteLength;
    if (size > BODY_LIMIT) return undefined;
    parts.push(part);
  }
  return Buffer.concat(parts);
}

/** Hands a listed request to its service with the session's token, and the answer back. */
async function relay(request: NextRequest, { params }: RouteContext<"/api/[api]/[...path]">): Promise<Response> {
  const { method, nextUrl } = request;
  const { api } = await params;
  const cookie = request.cookies.get(staff().cookieName)?.value;
  let opened = await staff().open(cookie);
  if (opened.state !== "open") return CLOSED[opened.state]();
  if (method !== "GET" && !staff().isOwnWrite(request, opened.session))
    return refuse(403, "이 화면에서 보낸 것이 아닙니다. 새로 고친 뒤 다시 하세요.");
  // The path as it was sent: a decoded one could name another route than the list was asked about.
  const path = nextUrl.pathname.slice(`/api/${api}/`.length);
  const address = addressOf(method, api, path);
  if (!address) return refuse(404, "콘솔에 없는 주소입니다.");
  const photo = method === "POST" && api === "member" && PHOTO.test(path);
  const body = method === "GET" ? null : photo ? request.body : await bodyOf(request);
  if (body === undefined || (photo && !(Number(request.headers.get("content-length") ?? Number.NaN) <= PHOTO_LIMIT))) return refuse(413, "보낸 내용이 너무 큽니다.");

  // Its connection ends with the browser's.
  const stop = new AbortController();
  request.signal.addEventListener("abort", () => stop.abort());
  const ask = async (token: string) => {
    const headers = asStaff(request, token);
    for (const name of PASSED_IN) {
      const value = request.headers.get(name);
      if (value) headers.set(name, value);
    }
    const slow = setTimeout(() => stop.abort(new Error("no answer began in time")), photo ? PHOTO_WITHIN_MS : ANSWERS_WITHIN_MS);
    try {
      // `duplex`: said by whoever sends a stream; TypeScript's own type does not know it yet.
      const init: RequestInit & { duplex: "half" } = { method, headers, body, duplex: "half", redirect: "manual", signal: stop.signal };
      return await asked(headers, () => fetch(address + nextUrl.search, init));
    } finally {
      clearTimeout(slow);
    }
  };

  try {
    let answer = await ask(opened.session.accessToken);
    if (answer.status === 401) {
      await answer.body?.cancel();
      opened = await staff().open(cookie, opened.session.accessToken);
      if (opened.state !== "open") return CLOSED[opened.state]();
      // It has gone by: the browser sends it again, now with the new token.
      if (photo) return CLOSED.unavailable();
      answer = await ask(opened.session.accessToken);
    }
    const person = api === "identity" && answer.ok && ENDS_SESSIONS.exec(path)?.[1];
    if (person) await staff().endAll(person);
    const headers = new Headers({ "cache-control": "no-store" });
    for (const name of PASSED_OUT) {
      const value = answer.headers.get(name);
      if (value) headers.set(name, value);
    }
    // Squeezed, news would wait for more of it.
    if (headers.get("content-type")?.startsWith("text/event-stream")) headers.set("cache-control", "no-store, no-transform");
    return new Response(answer.body, { status: answer.status, headers });
  } catch (error) {
    if (!request.signal.aborted) console.warn(`[relay] ${method} ${api} was not answered:`, error);
    return refuse(502, "서비스가 답하지 않았습니다. 잠시 뒤 다시 하세요.");
  }
}

export { relay as GET, relay as POST, relay as PUT, relay as DELETE };
