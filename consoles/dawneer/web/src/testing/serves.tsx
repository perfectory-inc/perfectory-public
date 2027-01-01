// What a screen's test stands on: the services' operations answered by the test, and the screen shown as the console shows it.
import { PlatformError } from "@perfectory/platform";
import { RELAY_BASE } from "@perfectory/platform/browser";
import { type Operation, RELAYED } from "@perfectory/platform/relay-staff";
import { I18nProvider } from "@perfectory/ui";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render } from "@testing-library/react";
import type { ReactElement } from "react";
import { afterEach, vi } from "vitest";

import type { SessionInfo } from "../api/session";
import { opened } from "../lib/opened";

afterEach(cleanup);

/** What an operation was asked with, in the shape of its own call; only what was given is there. */
export interface Asked {
  path?: Record<string, string>;
  query?: Record<string, string>;
  /** Those an operation reads. */
  headers?: Record<string, string>;
  body?: unknown;
}
type Answers = { [Name in Operation]?: (asked: Asked) => unknown };

const OPERATIONS = RELAYED.map((one) => ({ ...one, pattern: new URLPattern({ pathname: RELAY_BASE + one.pattern }) }));
const READ = ["if-match"];
/** The key of each new thing asked for, in order: that one asked again is the same is what a test looks at. */
export const keys: (string | null)[] = [];
/** What most screens ask beside their own; a test that looks at one answers it itself. */
const BESIDE: Answers = {
  region_lookup: () => ({ found: [] }),
  staffNames: () => ({ items: [] }),
  staffStream: () => new Promise(() => {}),
  staffReadConversation: () => undefined,
  staffSayTyping: () => undefined,
};

const given = <T,>(values: Record<string, T>) => (Object.keys(values).length > 0 ? values : undefined);

/**
 * Answers the page's calls: what a function gives is the body, nothing is 204, and a `PlatformError` is that refusal. What
 * no function answers never came.
 */
export function serves(answers: Answers): void {
  const all = { ...BESIDE, ...answers };
  keys.length = 0;
  vi.stubGlobal("fetch", async (address: string, { method = "GET", headers, body }: RequestInit = {}) => {
    const { pathname, searchParams } = new URL(address, "http://console.example.test");
    for (const { operationId, method: theirs, pattern } of OPERATIONS) {
      const found = theirs === method && pattern.exec({ pathname });
      if (!found) continue;
      const answer = all[operationId];
      if (!answer) throw new Error(`the test answers no ${operationId}`);
      const sent = new Headers(headers);
      if (method === "POST") keys.push(sent.get("idempotency-key"));
      const asked = {
        path: given(found.pathname.groups as Record<string, string>),
        query: given(Object.fromEntries(searchParams)),
        headers: given(Object.fromEntries(READ.flatMap((name) => (sent.has(name) ? [[name, sent.get(name)]] : [])))),
        body: typeof body === "string" ? JSON.parse(body) : (body ?? undefined),
      };
      try {
        const said = await answer(Object.fromEntries(Object.entries(asked).filter(([, value]) => value !== undefined)));
        if (said instanceof Response) return said;
        return said === undefined ? new Response(null, { status: 204 }) : Response.json(said);
      } catch (error) {
        if (!(error instanceof PlatformError)) throw error;
        return Response.json({ code: error.code }, { status: error.status });
      }
    }
    throw new Error(`no operation is ${method} ${pathname}`);
  });
}

/** A refusal by a service. */
export const refused = (status: number, code?: string) => new PlatformError(status, code, undefined);

/** Shows a screen; what it gives holds what the screen has read. */
export function shows(page: ReactElement): QueryClient {
  const queries = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  render(page, {
    wrapper: ({ children }) => (
      <I18nProvider locale="ko-KR">
        <QueryClientProvider client={queries}>{children}</QueryClientProvider>
      </I18nProvider>
    ),
  });
  return queries;
}

/** A synthetic id of a service's. */
export const id = (n: number) => `00000000-0000-7000-8000-${String(n).padStart(12, "0")}`;

/** Someone of the staff with these roles, signed in. */
export const staffWith = (...roles: string[]): SessionInfo => ({
  sub: "1",
  name: "한보기",
  email: "s@example.test",
  can: opened(roles),
  csrf: "x",
  gongzzang: "https://site.example.test",
  photos: "https://api.example.test",
  ends_in_seconds: 1800,
});
