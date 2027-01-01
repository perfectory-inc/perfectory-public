import { devices, type PlaywrightTestConfig } from "@playwright/test";
import stack from "./playwright.config.ts";

/** The web's production build, as `next build` left it (ci.yml), and nothing behind it. */
const web = "http://127.0.0.1:3000";
/** Where nothing listens: neither the browser nor the web's own server reaches a service. */
const nowhere = "http://127.0.0.1:9";

const config: PlaywrightTestConfig = {
  ...stack,
  testMatch: "screens.spec.ts",
  testIgnore: [],
  timeout: 60_000,
  // For the browser's own death alone (people.ts, secondTry).
  retries: 1,
  use: { ...stack.use, baseURL: web, proxy: { server: nowhere, bypass: "127.0.0.1" } },
  projects: [
    { name: "chrome", use: devices["Desktop Chrome"] },
    { name: "iphone", use: devices["iPhone 15"] },
  ],
  webServer: {
    command: "node ../products/gongzzang/apps/web/.next/standalone/products/gongzzang/apps/web/server.js",
    url: `${web}/login`,
    env: { HOSTNAME: "127.0.0.1", PORT: "3000", NODE_USE_ENV_PROXY: "1", HTTPS_PROXY: nowhere },
    stdout: "pipe",
  },
};
export default config;
