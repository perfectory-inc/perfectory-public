import "@testing-library/jest-dom/vitest";
import { afterEach } from "vitest";

// Provide required SP6-i env vars so static imports of @/lib/env do not throw.
// Tests that exercise env validation use vi.resetModules() + dynamic import()
// and set / delete these vars in their own beforeEach/it scope.
process.env.ZITADEL_ISSUER = "http://localhost:8443";
process.env.ZITADEL_CLIENT_ID = "test-client";
process.env.ZITADEL_AUDIENCE = "test-client";
process.env.ZITADEL_REDIRECT_URI = "http://localhost:3000/api/auth/callback";
// Respect an externally provided DATABASE_URL so the integration lane can target the CI service or a
// local database (infra/docker, host port 15432).
process.env.DATABASE_URL =
  process.env.DATABASE_URL ?? "postgres://gongzzang:changeme_local_only@localhost:15432/gongzzang";
process.env.NAVER_MAPS_CLIENT_ID = "test-naver-client";

// next-intl only logs a word it does not have or cannot fill, and shows something else: a screen that lacks the word would
// pass here. Its errors begin with their code, as `MISSING_MESSAGE` and `FORMATTING_ERROR`.
const wrong: string[] = [];
const log = console.error;
console.error = (...said: unknown[]) => {
  if (/^Error: [A-Z]+_[A-Z]+\b/.test(String(said[0]))) wrong.push(String(said[0]));
  log(...said);
};
afterEach(() => {
  const words = wrong.splice(0);
  if (words.length > 0) throw new Error(words.join("\n"));
});

// The DOM of the tests has none. This one says nothing; a test that has news gives its own.
globalThis.EventSource ??= class extends EventTarget {
  close() {}
} as unknown as typeof EventSource;

// A screen that stands in for a broken one tells the server (lib/faults.ts): no server is here.
if (typeof window !== "undefined") navigator.sendBeacon = () => true;
