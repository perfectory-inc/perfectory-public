import "@testing-library/jest-dom/vitest";

// Provide required SP6-i env vars so static imports of @/lib/env do not throw.
// Tests that exercise env validation use vi.resetModules() + dynamic import()
// and set / delete these vars in their own beforeEach/it scope.
process.env.ZITADEL_ISSUER = "http://localhost:8443";
process.env.ZITADEL_CLIENT_ID = "test-client";
process.env.ZITADEL_AUDIENCE = "test-client";
process.env.ZITADEL_REDIRECT_URI = "http://localhost:3000/api/auth/callback";
// Respect an externally provided DATABASE_URL so the integration lane can target the CI service or a
// local database (infrastructure/docker, host port 15432).
process.env.DATABASE_URL =
  process.env.DATABASE_URL ?? "postgres://gongzzang:changeme_local_only@localhost:15432/gongzzang";
process.env.SESSION_SECRET = "test-secret-placeholder-32-chars-x";
process.env.NAVER_MAPS_CLIENT_ID = "test-naver-client";
