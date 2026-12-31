// @vitest-environment node

import { readFileSync } from "node:fs";
import { NextRequest } from "next/server";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { DOCUMENT_ACCEPT } from "@/lib/data/business";
import words from "@/lib/i18n/messages/business.ko.json";
import { COOKIE, heldBy, signedInAs, web } from "../../web-session";

const checkRate = vi.hoisted(() => vi.fn());
vi.mock("@/lib/ratelimit", () => ({ checkRate }));
vi.mock("@perfectory/web-session", async (original) =>
  (await import("../../web-session")).mocked(original),
);

const { env } = await import("@/lib/env");
const relay = await import("@/app/api/platform/[...path]/route");
const { inPlace } = await import("@/lib/platform/body");
const { siteOrigin } = await import("@/lib/site-origin");
const { config } = await import("@/proxy");

const upstream = vi.fn<typeof fetch>();

const TAKES: Record<"paper_upload" | "photo_upload", { media_types: string[]; max_bytes: number }> =
  JSON.parse(
    readFileSync("../../../../platforms/foundation-platform/config/member.contract.json", "utf8"),
  )["x-member"];
/** The largest file a service takes through here. */
const MOST = Math.max(TAKES.paper_upload.max_bytes, TAKES.photo_upload.max_bytes);

type Method = "DELETE" | "GET" | "PATCH" | "POST" | "PUT";
type Ask = { signedIn?: boolean; headers?: Record<string, string>; body?: BodyInit };

function ask(method: Method, path: string, { signedIn = true, headers = {}, body }: Ask = {}) {
  const size = body instanceof Uint8Array ? body.length : String(body ?? "").length;
  return relay[method](
    new NextRequest(`${siteOrigin()}/api/platform${path}`, {
      method,
      ...(body === undefined ? {} : { body, duplex: "half" }),
      headers: {
        ...(method === "GET" ? {} : { origin: siteOrigin(), "content-length": String(size) }),
        ...(signedIn ? { cookie: COOKIE } : {}),
        ...headers,
      },
    }),
  );
}

const sentBody = async (call: number) =>
  new Uint8Array(await new Response(upstream.mock.calls[call]?.[1]?.body).arrayBuffer());

beforeEach(() => {
  vi.resetAllMocks();
  checkRate.mockResolvedValue({ allowed: true, remaining: 1 });
  signedInAs(heldBy("user_1"));
  upstream.mockImplementation(async () => Response.json({ ok: true }));
  vi.stubGlobal("fetch", upstream);
});

describe("which operations are relayed", () => {
  type Operation = { operationId: string; security?: Record<string, unknown>[] };
  const documents = ["listing", "member"].map(
    (service) =>
      JSON.parse(
        readFileSync(
          `../../../../platforms/foundation-platform/generated/openapi/${service}.v1.json`,
          "utf8",
        ),
      ) as { paths: Record<string, Record<string, Operation>> },
  );
  const paths = documents.flatMap((document) => Object.entries(document.paths));
  const all = paths.flatMap(([path, methods]) =>
    Object.entries(methods).map(([method, { operationId, security }]) => ({
      method: method.toUpperCase() as Method,
      path: path.replace(/\{\w+\}/g, "x"),
      // Leaving also ends the web's own sessions, so it has its own route (/api/auth/withdraw).
      forMembers:
        (security?.some((door) => "memberToken" in door) ?? false) && operationId !== "leave",
      forAnyone: security?.some((door) => Object.keys(door).length === 0) ?? false,
    })),
  );

  it("sends without a session only what anyone may ask, and answers the rest 401 or 404", async () => {
    signedInAs(null);
    for (const { method, path, forMembers, forAnyone } of all) {
      const status = forAnyone ? 200 : forMembers ? 401 : 404;
      expect([path, (await ask(method, path)).status]).toEqual([path, status]);
    }
    const open = all.filter(({ forAnyone }) => forAnyone);
    expect(new Set(open.map(({ method }) => method))).toEqual(new Set(["GET"]));
    expect(upstream).toHaveBeenCalledTimes(open.length);
    for (const [, init] of upstream.mock.calls)
      expect(new Headers(init?.headers).get("authorization")).toBeNull();
  });

  it("sends only the members' and anyone's operations with a session", async () => {
    for (const { method, path } of all) await ask(method, path);
    const relayed = all.filter(({ forMembers, forAnyone }) => forMembers || forAnyone);
    expect(upstream).toHaveBeenCalledTimes(relayed.length);
    expect(relayed.length).toBeLessThan(all.length);
  });

  it.each([
    "/v1/me/../staff/members",
    "/v1/me/%2e%2e/staff/members",
    "/v1/me/documents/..%2f..%2fstaff%2fmembers/x",
    "//v1/me",
    "/v1/me/",
    "/v1/nothing",
  ])("does not relay %s", async (path) => {
    expect((await ask("GET", path)).status).toBe(404);
    expect(upstream).not.toHaveBeenCalled();
  });
});

describe("a call that is let by", () => {
  it("goes to the service that answers it", async () => {
    await ask("GET", "/v1/listings/count?filter=x");
    await ask("GET", "/v1/me");
    expect(upstream.mock.calls.map(([address]) => String(address))).toEqual([
      `${env.FOUNDATION_PLATFORM_LISTING_API_URL}/v1/listings/count?filter=x`,
      `${env.FOUNDATION_PLATFORM_MEMBER_API_URL}/v1/me`,
    ]);
  });

  it("carries the member's token and what the service needs, never the cookie", async () => {
    const answer = await ask("PUT", "/v1/me/interests/listing/a%2Fb?x=1", {
      headers: {
        "if-match": '"3"',
        "idempotency-key": "key_1",
        "x-request-id": "req_1",
        authorization: "Bearer theirs",
      },
    });
    const [address, init] = upstream.mock.calls[0] ?? [];
    expect(new URL(String(address)).pathname + new URL(String(address)).search).toBe(
      "/v1/me/interests/listing/a%2Fb?x=1",
    );
    const sent = new Headers(init?.headers);
    expect(sent.get("authorization")).toBe("Bearer first");
    expect(sent.get("if-match")).toBe('"3"');
    expect(sent.get("idempotency-key")).toBe("key_1");
    expect(sent.get("cookie")).toBeNull();
    expect(sent.get("accept-encoding")).toBe("identity");
    expect(answer.headers.get("x-request-id")).toBe("req_1");
  });

  it("passes news on as it comes for as long as it lasts, and cuts any other answer that is late", async () => {
    vi.useFakeTimers();
    try {
      let left = false;
      upstream.mockImplementation(async (address) => {
        const news = String(address).endsWith("/v1/me/stream");
        const body = new ReadableStream({
          start: (out) => out.enqueue(new TextEncoder().encode("event: again\ndata: {}\n\n")),
          cancel: () => {
            left = true;
          },
        });
        return new Response(body, {
          headers: { "content-type": news ? "text/event-stream" : "application/json" },
        });
      });
      const opened = await ask("GET", "/v1/me/stream");
      expect(opened.headers.get("cache-control")).toContain("no-transform");
      const heard = opened.body?.getReader();
      expect(new TextDecoder().decode((await heard?.read())?.value)).toContain("event: again");
      await ask("GET", "/v1/me");
      await vi.advanceTimersByTimeAsync(240_000);
      const cut = upstream.mock.calls.map(([, init]) => init?.signal?.aborted);
      expect(cut).toEqual([false, true]);
      await heard?.cancel();
      expect(left).toBe(true);
    } finally {
      vi.useRealTimers();
    }
  });

  describe("news as it comes", () => {
    const STILL = "event: still\ndata: {}\nid: 1\n\n";
    const WORD = 'event: conversation\ndata: {"conversation_id":"x"}\nid: 2\n\n';

    /** A screen that is open: what it hears of what the service says, and whether the service was let go. */
    async function listens() {
      let say = (_: string) => {};
      const left = vi.fn();
      const body = new ReadableStream({
        start: (out) => {
          say = (text) => out.enqueue(new TextEncoder().encode(text));
        },
        cancel: left,
      });
      upstream.mockResolvedValueOnce(
        new Response(body, { headers: { "content-type": "text/event-stream" } }),
      );
      const heard = (await ask("GET", "/v1/me/stream")).body?.getReader();
      const next = async (text: string) => {
        say(text);
        const { done, value } = (await heard?.read()) ?? {};
        return done ? "over" : new TextDecoder().decode(value);
      };
      return { next, left };
    }

    it("is over for a browser that signed out, before another word of it is let by", async () => {
      const { next, left } = await listens();
      // Another screen that hears nothing asks nothing.
      await listens();
      expect(await next(WORD)).toBe(WORD);
      expect(web.read.mock.calls).toEqual([["cookie_1"]]);
      signedInAs(null);
      expect(await next(STILL)).toBe(STILL);
      expect(web.read).toHaveBeenCalledTimes(1);
      expect(await next(STILL + WORD)).toBe("over");
      await vi.waitFor(() => expect(left).toHaveBeenCalled());
    });

    it("breaks off, the word unsaid, when nobody can say who is signed in", async () => {
      const { next, left } = await listens();
      web.read.mockRejectedValueOnce(new Error("the database is away"));
      await expect(next(WORD)).rejects.toThrow("the database is away");
      await vi.waitFor(() => expect(left).toHaveBeenCalled());
    });
  });

  it("gives a file back as it came, and lets nothing in it run", async () => {
    upstream.mockResolvedValue(
      new Response(new Uint8Array([1, 2, 3]), {
        headers: { "content-type": "image/png", "set-cookie": "a=b" },
      }),
    );
    const answer = await ask("GET", "/v1/me/documents/x");
    expect(new Uint8Array(await answer.arrayBuffer())).toEqual(new Uint8Array([1, 2, 3]));
    expect(answer.headers.get("content-type")).toBe("image/png");
    expect(answer.headers.get("set-cookie")).toBeNull();
    expect(answer.headers.get("content-security-policy")).toContain("default-src 'none'");
  });

  it("gives back an answer without a body and a refusal as the service said it", async () => {
    upstream.mockResolvedValueOnce(new Response(null, { status: 204 }));
    expect((await ask("DELETE", "/v1/me/interests/listing/x")).status).toBe(204);
    upstream.mockResolvedValueOnce(Response.json({ code: "no-such-invite" }, { status: 404 }));
    const refused = await ask("GET", "/v1/invites/x");
    expect([refused.status, await refused.json()]).toEqual([404, { code: "no-such-invite" }]);
  });

  it("sends a refused token's call once more, whole, with a new token", async () => {
    upstream.mockResolvedValueOnce(new Response(null, { status: 401 }));
    const body = crypto.getRandomValues(new Uint8Array(60_000));
    const headers = { "content-type": "image/png" };
    expect((await ask("POST", "/v1/me/documents?kind=other", { body, headers })).status).toBe(200);
    expect(await sentBody(0)).toEqual(body);
    expect(await sentBody(1)).toEqual(body);
    expect(new Headers(upstream.mock.calls[1]?.[1]?.headers).get("authorization")).toBe(
      "Bearer second",
    );
    expect(web.end).not.toHaveBeenCalled();
  });

  it("sends once more, whole, what has a key when the service gave no answer", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    const body = JSON.stringify({ text: "합성" });
    const say = (headers: Record<string, string>) =>
      ask("POST", "/v1/me/conversations/x/messages", {
        body,
        headers: { ...headers, "content-length": String(Buffer.byteLength(body)) },
      });
    upstream.mockRejectedValueOnce(new TypeError("fetch failed"));
    expect((await say({ "idempotency-key": "k" })).status).toBe(200);
    for (const call of [0, 1]) {
      expect(new TextDecoder().decode(await sentBody(call))).toBe(body);
      expect(new Headers(upstream.mock.calls[call]?.[1]?.headers).get("idempotency-key")).toBe("k");
    }
    upstream.mockClear().mockRejectedValue(new TypeError("fetch failed"));
    expect((await say({})).status).toBe(502);
    expect(upstream).toHaveBeenCalledTimes(1);
    upstream.mockClear().mockRejectedValue(new DOMException("late", "TimeoutError"));
    expect((await say({ "idempotency-key": "k" })).status).toBe(504);
    expect(upstream).toHaveBeenCalledTimes(1);
  });

  it("ends the session whose new token is refused too", async () => {
    upstream.mockResolvedValue(new Response(null, { status: 401 }));
    expect((await ask("GET", "/v1/me")).status).toBe(401);
    expect(upstream).toHaveBeenCalledTimes(2);
    expect(web.end).toHaveBeenCalledWith("cookie_1");
  });
});

describe("a call that is refused", () => {
  const codeOf = async (answer: Response) => [answer.status, (await answer.json()).code];

  it.each(["https://elsewhere.invalid", "null", ""])("refuses a write from %j", async (origin) => {
    const answer = await ask("POST", "/v1/me/notifications/read", { headers: { origin } });
    expect(await codeOf(answer)).toEqual([403, "other-origin"]);
    expect(upstream).not.toHaveBeenCalled();
  });

  it("clears the cookie of a session that is over", async () => {
    signedInAs(null);
    const answer = await ask("GET", "/v1/me");
    expect(answer.headers.get("set-cookie")).toBe(web.signedOutCookie);
    expect(await codeOf(answer)).toEqual([401, "session-required"]);
  });

  it("counts reads, writes and the map's tiles a member at a time", async () => {
    checkRate.mockResolvedValue({ allowed: false, remaining: 0 });
    expect(await codeOf(await ask("GET", "/v1/me"))).toEqual([429, "too-many-requests"]);
    expect(await codeOf(await ask("POST", "/v1/me/claims"))).toEqual([429, "too-many-requests"]);
    expect((await ask("GET", "/v1/listings/tiles/10/873/396")).status).toBe(429);
    expect(checkRate.mock.calls.map(([key, limit, seconds]) => [key, limit, seconds])).toEqual([
      ["api-proxy:authenticated-read:user_1", 1200, 60],
      ["api-proxy:privileged-write:user_1", 300, 60],
      ["api-proxy:map-tile-read:user_1", 720, 60],
    ]);
  });

  it("says of a paper the kinds and the size the member service takes", () => {
    expect(DOCUMENT_ACCEPT.split(",")).toEqual(TAKES.paper_upload.media_types);
    const most = `${TAKES.paper_upload.max_bytes / 1024 / 1024}MB`;
    expect(words.business.certificate.help).toContain(most);
  });

  it.each([
    ["application/json", 1024 * 1024 + 1, 413, "body-too-large"],
    ["image/png", MOST + 1, 413, "body-too-large"],
    ["image/png", MOST, 400, "body-broken"],
    ["image/png", 5, 400, "body-broken"],
    ["image/png", 1, 400, "body-broken"],
  ])("refuses a %s body said to be of %i bytes", async (type, size, status, code) => {
    const headers = { "content-type": type, "content-length": String(size) };
    const answer = await ask("POST", "/v1/me/documents?kind=other", { body: "abc", headers });
    expect(await codeOf(answer)).toEqual([status, code]);
    expect(upstream).not.toHaveBeenCalled();
  });

  it("refuses a body that does not say its length", async () => {
    const headers = { "transfer-encoding": "chunked", "content-length": "" };
    const answer = await ask("POST", "/v1/me/claims", { body: "{}", headers });
    expect(await codeOf(answer)).toEqual([411, "length-required"]);
    expect(upstream).not.toHaveBeenCalled();
  });

  it("sends on a write without a body that comes as an empty chunked one", async () => {
    const headers = { "transfer-encoding": "chunked", "content-length": "" };
    const body = new ReadableStream({ start: (stream) => stream.close() });
    const answer = await ask("POST", "/v1/listings/photos/019e0000-0000-7000-8000-000000000001", {
      body,
      headers,
    });
    expect(answer.status).toBe(200);
    expect(upstream).toHaveBeenCalledOnce();
  });

  it("says the service is not there when it, or the issuer, does not answer", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    upstream.mockRejectedValueOnce(new TypeError("fetch failed"));
    expect(await codeOf(await ask("GET", "/v1/me"))).toEqual([502, "service-unavailable"]);
    upstream.mockRejectedValueOnce(new DOMException("late", "TimeoutError"));
    expect(await codeOf(await ask("GET", "/v1/me"))).toEqual([504, "service-too-slow"]);
    upstream.mockResolvedValueOnce(new Response(null, { status: 401 }));
    web.open.mockImplementation(async (_cookie, rejected) =>
      rejected ? { state: "unavailable" } : { state: "open", session: heldBy("user_1") },
    );
    expect(await codeOf(await ask("GET", "/v1/me"))).toEqual([502, "service-unavailable"]);
    expect(web.end).not.toHaveBeenCalled();
  });
});

describe("large files", () => {
  const FILE = { headers: { "content-type": "image/png" } };

  const by = (person: string) =>
    web.open.mockResolvedValueOnce({ state: "open", session: heldBy(person) });

  it("holds eight at once and lets the rest wait their turn", async () => {
    const answers: (() => void)[] = [];
    upstream.mockImplementation(
      () => new Promise((answer) => answers.push(() => answer(Response.json({})))),
    );
    const files = Array.from({ length: 20 }, (_, n) => {
      by(`user_${n % 5}`);
      return ask("POST", "/v1/me/documents?kind=other", {
        body: new Uint8Array(1_100_000),
        ...FILE,
      });
    });
    let most = 0;
    for (let answered = 0; answered < 20; answered += 1) {
      await vi.waitFor(() => expect(answers.length).toBeGreaterThan(answered));
      await new Promise((later) => setTimeout(later, 5));
      most = Math.max(most, answers.length - answered);
      answers[answered]?.();
    }
    expect((await Promise.all(files)).map(({ status }) => status)).toEqual(Array(20).fill(200));
    expect(most).toBe(8);
  });

  it("lets one person hold four, so another's file goes at once, and drops who has gone", async () => {
    const answers: (() => void)[] = [];
    upstream.mockImplementation(
      () => new Promise((answer) => answers.push(() => answer(Response.json({})))),
    );
    const file = (sub: string, gone = new AbortController().signal) =>
      inPlace(sub, gone, async () => (await fetch(`https://service.test/${sub}`)).status);
    const left = new AbortController();
    const mine = [file("a"), file("a"), file("a"), file("a"), file("a", left.signal), file("a")];
    const theirs = file("b");
    const sent = () => upstream.mock.calls.map(([address]) => String(address).at(-1)).join("");
    expect(sent()).toBe("aaaab");
    left.abort();
    await expect(mine[4]).rejects.toMatchObject({ status: 400 });
    answers[0]?.();
    await vi.waitFor(() => expect(sent()).toBe("aaaaba"));
    for (const answer of answers) answer();
    expect(await Promise.all([mine[5], theirs])).toEqual([200, 200]);
  });

  it("gives up a body that does not arrive, and its place with it", async () => {
    vi.useFakeTimers();
    try {
      const stuck = Array.from({ length: 8 }, (_, n) => {
        by(`user_${n % 2}`);
        return ask("POST", "/v1/me/documents?kind=other", {
          body: new ReadableStream({ start: (out) => out.enqueue(new Uint8Array(10)) }),
          headers: { ...FILE.headers, "content-length": "2000000" },
        });
      });
      by("user_9");
      const waits = ask("POST", "/v1/me/documents?kind=other", {
        body: new Uint8Array(1_100_000),
        ...FILE,
      });
      await vi.advanceTimersByTimeAsync(239_000);
      expect(upstream).not.toHaveBeenCalled();
      await vi.advanceTimersByTimeAsync(2_000);
      for (const answer of await Promise.all(stuck)) expect(answer.status).toBe(408);
      expect((await waits).status).toBe(200);
    } finally {
      vi.useRealTimers();
    }
  });
});

it("is the one path proxy.ts does not run on", () => {
  const [matcher] = config.matcher;
  const runs = (path: string) => new RegExp(`^${matcher}$`).test(path);
  expect(runs("/api/platform/v1/me")).toBe(false);
  for (const path of ["/listings", "/me", "/api/auth/sign-in", "/api/platforms"])
    expect([path, runs(path)]).toEqual([path, true]);
});
