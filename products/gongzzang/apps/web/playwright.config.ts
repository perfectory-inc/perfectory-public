import { defineConfig, devices } from "@playwright/test";
import { DEFAULT_E2E_PLAYWRIGHT_PORT, resolvePlaywrightRuntime } from "./playwright-runtime";

const runtime = resolvePlaywrightRuntime({
  env: process.env,
  defaultPort: DEFAULT_E2E_PLAYWRIGHT_PORT,
});

export default defineConfig({
  testDir: "./tests/e2e",
  outputDir: runtime.outputDir,
  fullyParallel: false,
  forbidOnly: !!process.env.CI,
  retries: process.env.CI ? 2 : 0,
  workers: process.env.CI ? 1 : undefined,
  reporter: [["list"], ["html", { open: "never", outputFolder: runtime.reportDir }]],
  use: {
    baseURL: runtime.baseURL,
    trace: "on-first-retry",
  },
  projects: [
    {
      name: "chromium",
      use: { ...devices["Desktop Chrome"] },
    },
  ],
  webServer: {
    command: runtime.command,
    url: runtime.webServerUrl,
    reuseExistingServer: runtime.reuseExistingServer,
    timeout: 120000,
    env: {
      GONGZZANG_API_URL: process.env.GONGZZANG_API_URL ?? "http://localhost:8080",
      NAVER_MAPS_CLIENT_ID: process.env.NAVER_MAPS_CLIENT_ID ?? "ci-e2e-naver-client",
      NEXT_PUBLIC_TILES_MANIFEST_URL:
        process.env.NEXT_PUBLIC_TILES_MANIFEST_URL ??
        "http://localhost:18082/v1/tiles/runtime-manifest",
      ZITADEL_ISSUER: process.env.ZITADEL_ISSUER ?? "http://localhost:8443",
      ZITADEL_CLIENT_ID: process.env.ZITADEL_CLIENT_ID ?? "ci-placeholder",
      ZITADEL_ORGANIZATION_ID: process.env.ZITADEL_ORGANIZATION_ID ?? "ci-placeholder",
      ZITADEL_AUDIENCE: process.env.ZITADEL_AUDIENCE ?? "ci-placeholder",
      ZITADEL_REDIRECT_URI: process.env.ZITADEL_REDIRECT_URI ?? runtime.zitadelRedirectUri,
      DATABASE_URL:
        process.env.DATABASE_URL ??
        "postgres://gongzzang:changeme_local_only@localhost:15432/gongzzang",
      SESSION_SECRET: process.env.SESSION_SECRET ?? "ci-placeholder-secret-32-bytes-padding-ok",
      INTERNAL_AUTH_SECRET:
        process.env.INTERNAL_AUTH_SECRET ?? "ci-e2e-internal-auth-secret-32-valid",
    },
  },
});
