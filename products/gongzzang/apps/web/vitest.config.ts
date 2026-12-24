import react from "@vitejs/plugin-react";
import { configDefaults, defineConfig } from "vitest/config";

// Two lanes, one declaration. `test.projects` is Vitest's own mechanism for this
// (it replaced the deprecated `test.workspace`), so the shared plugin, alias and
// setup are stated once instead of copied into a second config file that can
// drift from this one.
//
// `tests/integration/` is one lane and every other test file is the other, so a test
// runs wherever it is written.
export default defineConfig({
  plugins: [react()],
  resolve: {
    alias: {
      "@": new URL("./", import.meta.url).pathname,
    },
  },
  test: {
    globals: true,
    setupFiles: ["./tests/setup.ts"],
    projects: [
      {
        extends: true,
        test: {
          // The CI unit step (`pnpm turbo test` -> `vitest run --project unit`):
          // deterministic, mocked, no backing services.
          name: "unit",
          environment: "happy-dom",
          exclude: [...configDefaults.exclude, "tests/integration/**"],
          // Keep filesystem-scanning contract tests deterministic on Windows and CI
          // runners. The default worker count can starve module imports long enough
          // to trip Vitest's 5s timeout.
          maxWorkers: 2,
        },
      },
      {
        extends: true,
        test: {
          // Database-backed request/session flows. Run by `pnpm test:integration`
          // against the service container, never by the unit step. One file at a
          // time: they share the database's session tables and empty them per test.
          name: "integration",
          environment: "node",
          fileParallelism: false,
          include: ["tests/integration/**/*.test.{ts,tsx}"],
        },
      },
    ],
  },
});
