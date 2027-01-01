import type { Opened } from "@perfectory/web-session";
import { asked } from "@perfectory/web-session/again";
import { REQUEST_ID, requestIdOf } from "@perfectory/web-session/request-id";
import type { NextRequest } from "next/server";
import { askedFor } from "../../../../server/relay";
import { ANSWERS_WITHIN_MS, asStaff } from "../../../../server/services";
import { staff } from "../../../../server/staff";

/** The largest body relayed: a decision is a few hundred bytes. */
const BODY_LIMIT = 64 * 1024;
/** A photo is handed on as it comes, never held: a few at once would fill this server's memory. The most the member
 * service takes, and how long one may take to come and be answered. */
const PHOTO_LIMIT = 10 * 1024 * 1024;
const PHOTO_WITHIN_MS = 60_000;
const PASSED_IN = ["content-type", "if-match", "if-none-match", "idempotency-key"];
/** How long an answer may be kept, and by what it is asked again, is its service's to say. One that says nothing is not kept. */
const PASSED_OUT = ["content-type", "cache-control", "etag"];

/** After these a person is signed out of every browser. Roles need no such thing: each request goes by what they are now. */
const ENDS_SESSIONS: readonly string[] = ["deactivateStaff", "makeStaffPasswordLink"];

/** Refuses in the services' own form, so a screen reads one `detail` whoever refused. */
const refuse = (status: number, detail: string) =>
  Response.json({ status, detail }, { status, headers: { "cache-control": "no-store", "content-type": "application/problem+json" } });

const CLOSED = {
  "signed-out": () => refuse(401, "로그인이 끝났습니다. 다시 로그인하세요."),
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

/** Relays a request under one number, which the service's log, this one's and the answer all name. */
async function relay(request: NextRequest): Promise<Response> {
  const number = requestIdOf(request.headers, ["cf-ray"]);
  const answer = await handed(request, number);
  answer.headers.set(REQUEST_ID, number);
  return answer;
}

/** Hands a listed request to its service with the session's token, and the answer back. */
async function handed(request: NextRequest, number: string): Promise<Response> {
  const { method, nextUrl } = request;
  const cookie = request.cookies.get(staff().cookieName)?.value;
  let opened = await staff().open(cookie);
  if (opened.state !== "open") return CLOSED[opened.state]();
  if (method !== "GET" && !staff().isOwnWrite(request, opened.session))
    return refuse(403, "이 화면에서 보낸 것이 아닙니다. 새로 고친 뒤 다시 하세요.");
  const asks = askedFor(method, nextUrl.pathname);
  if (!asks) return refuse(404, "콘솔에 없는 주소입니다.");
  const { address, operation, path } = asks;
  const photo = operation.operationId === "staffUploadConversationPhoto";
  const body = method === "GET" ? null : photo ? request.body : await bodyOf(request);
  if (body === undefined || (photo && !(Number(request.headers.get("content-length") ?? Number.NaN) <= PHOTO_LIMIT))) return refuse(413, "보낸 내용이 너무 큽니다.");

  // Its connection ends with the browser's.
  const stop = new AbortController();
  request.signal.addEventListener("abort", () => stop.abort());
  const ask = async (token: string) => {
    const headers = operation.signedIn ? asStaff(request, token) : new Headers();
    headers.set(REQUEST_ID, number);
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
    const person = ENDS_SESSIONS.includes(operation.operationId) && path.user_id;
    if (person && answer.ok) await staff().endAll(person);
    const headers = new Headers({ "cache-control": "no-store" });
    for (const name of PASSED_OUT) {
      const value = answer.headers.get(name);
      if (value) headers.set(name, value);
    }
    // Squeezed, news would wait for more of it.
    if (headers.get("content-type")?.startsWith("text/event-stream")) headers.set("cache-control", "no-store, no-transform");
    return new Response(answer.body, { status: answer.status, headers });
  } catch (error) {
    if (!request.signal.aborted) console.warn(`[relay] ${number} ${operation.operationId} was not answered:`, error);
    // One that was waited for to the end is not worth another wait: the screen asks no more by itself.
    return refuse(stop.signal.aborted ? 504 : 502, "서비스가 답하지 않았습니다. 잠시 뒤 다시 하세요.");
  }
}

export { relay as GET, relay as POST, relay as PUT, relay as DELETE };
