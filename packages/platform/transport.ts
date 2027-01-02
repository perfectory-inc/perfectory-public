import { asked } from "@perfectory/web-session/again";
import { REQUEST_ID } from "@perfectory/web-session/request-id";

/**
 * What a platform service refused: its status, the code it gives (`code`), its whole answer, and the number both logs
 * have the request under.
 */
export class PlatformError extends Error {
  override name = "PlatformError";
  constructor(
    readonly status: number,
    readonly code: string | undefined,
    readonly body: unknown,
    readonly requestId?: string | undefined,
  ) {
    super(`the platform answered ${status}${code ? ` ${code}` : ""}`);
  }
}

const DOT_SEGMENT = /(^|\/)(\.|%2e){1,2}(?=\/|\?|$)/i;

/**
 * The one way out of every generated client. The address before the path is put here and not in the client's `baseUrl`:
 * a query key holds the `baseUrl`, so a page read on the server would not match the browser's, and would carry the
 * inner address in its HTML.
 */
export function through(prefix: () => string, send: typeof fetch = (...a) => fetch(...a)) {
  return async (input: RequestInfo | URL, init: RequestInit = {}): Promise<Response> => {
    const path = String(input);
    if (DOT_SEGMENT.test(path)) throw new TypeError("a path value may not be a dot segment");
    const headers = new Headers(init.headers);
    // So that one whose answer was lost on the way is sent again and done once. A screen that sends its own again after
    // an error names it itself.
    if (init.method === "POST" && !headers.has("idempotency-key")) {
      headers.set("idempotency-key", crypto.randomUUID());
    }
    // The generated call says the document's first media type; the file knows its own.
    if (init.body instanceof Blob && init.body.type) headers.set("content-type", init.body.type);
    const answer = await asked(headers, () => send(prefix() + path, { ...init, headers }));
    if (answer.ok) return answer;
    const body: unknown = await answer.json().catch(() => undefined);
    const code = (body as { code?: unknown } | undefined)?.code;
    const number = answer.headers.get(REQUEST_ID) ?? undefined;
    throw new PlatformError(
      answer.status,
      typeof code === "string" ? code : undefined,
      body,
      number,
    );
  };
}
