import { defineConfig, devices } from "@playwright/test";

export default defineConfig({
  // Those run on the web's build alone (screens.config.ts).
  testIgnore: "screens.spec.ts",
  forbidOnly: true,
  fullyParallel: true,
  workers: 3,
  timeout: 180_000,
  expect: { timeout: 20_000 },
  reporter: [["list"]],
  use: {
    baseURL: `https://${process.env.WEB_HOST}`,
    locale: "ko-KR",
    ignoreHTTPSErrors: true,
    trace: "retain-on-failure",
    screenshot: "only-on-failure",
    actionTimeout: 20_000,
    // Every name is this machine's edge (run.sh) or nothing: a screen that asks a host nobody stands in for fails.
    proxy: { server: "http://127.0.0.1:9", bypass: process.env.EDGE_NAMES },
  },
  projects: [
    { name: "chrome", use: devices["Desktop Chrome"], testIgnore: ["screens.spec.ts", "scale.spec.ts", "back.spec.ts"] },
    { name: "iphone", use: devices["iPhone 15"], testMatch: "member.spec.ts" },
    { name: "scale", use: devices["Desktop Chrome"], testMatch: "scale.spec.ts", dependencies: ["chrome", "iphone"] },
    { name: "back", use: devices["Desktop Chrome"], testMatch: "back.spec.ts", dependencies: ["scale"], fullyParallel: false },
  ],
});
