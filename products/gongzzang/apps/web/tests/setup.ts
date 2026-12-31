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

// next-intl only logs a word its provider does not have, and shows the key: a panel whose page does not load the word
// would pass here and show the key to people.
const missing: string[] = [];
const log = console.error;
console.error = (...said: unknown[]) => {
  if (String(said[0]).includes("MISSING_MESSAGE")) missing.push(String(said[0]));
  log(...said);
};
afterEach(() => {
  const words = missing.splice(0);
  if (words.length > 0) throw new Error(words.join("\n"));
});

// No server is here, and the DOM of the tests would really ask the one an address names: a test says what it answers.
if (typeof window !== "undefined") {
  navigator.sendBeacon = () => true;
  globalThis.fetch = async () => {
    throw new TypeError("no server is here");
  };
}
