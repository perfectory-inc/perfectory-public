import { configDefaults, defineConfig } from "vitest/config";

const noDatabase = !process.env.CI && !process.env.DATABASE_URL;

export default defineConfig({
  test: {
    environment: "node",
    setupFiles: ["./vitest.setup.ts"],
    // The sign-in and the relay over a real session table: CI has one, a laptop when it is given (README.md).
    exclude: [...configDefaults.exclude, ...(noDatabase ? ["src/server/server.test.ts"] : [])],
    // server.test.ts puts its own issuer and services in the place of these.
    env: {
      DAWNEER_PUBLIC_BASE_URL: "https://console.example.test",
      DAWNEER_ZITADEL_ISSUER_URL: "https://login.example.test",
      DAWNEER_ZITADEL_PROJECT_ID: "999990000000000001",
      DAWNEER_ZITADEL_ORG_ID: "999990000000000002",
      OIDC_CLIENT_ID: "web-test-client",
      OIDC_CLIENT_SECRET: "web-test-secret",
      DAWNEER_FOUNDATION_API_BASE_URL: "http://foundation.example.test/",
      DAWNEER_IDENTITY_API_BASE_URL: "http://identity.example.test",
      DAWNEER_LISTING_API_BASE_URL: "https://api.example.test",
      DAWNEER_DOCUMENT_PHOTO_ORIGIN: "https://photos.example.test",
      DAWNEER_GONGZZANG_BASE_URL: "https://site.example.test",
      DAWNEER_DATABASE_URL: process.env.DATABASE_URL ?? "postgres://nobody@db.example.test/nothing",
    },
  },
});
