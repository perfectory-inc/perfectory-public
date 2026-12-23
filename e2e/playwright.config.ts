import { defineConfig, devices } from "@playwright/test";

const ours = ["WEB_HOST", "API_HOST", "ISSUER_HOST", "CONSOLE_HOST"].map((name) => `MAP ${process.env[name]} 127.0.0.1`);
const stores = ["MAP *.r2.cloudflarestorage.com 127.0.0.1", "MAP *.amazonaws.com 127.0.0.1"];

export default defineConfig({
  testMatch: "*.spec.ts",
  forbidOnly: true,
  timeout: 180_000,
  expect: { timeout: 20_000 },
  reporter: [["list"]],
  use: {
    ...devices["Desktop Chrome"],
    locale: "ko-KR",
    ignoreHTTPSErrors: true,
    trace: "retain-on-failure",
    screenshot: "only-on-failure",
    actionTimeout: 20_000,
    // Every name is this machine's edge or nothing: a screen that asks a host nobody stands in for fails.
    launchOptions: { args: [`--host-resolver-rules=${[...ours, ...stores, "MAP * ~NOTFOUND"].join(",")}`] },
  },
});
