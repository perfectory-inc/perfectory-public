// @vitest-environment node

import { afterEach, expect, it, vi } from "vitest";

afterEach(() => {
  vi.doUnmock("@/lib/env");
  vi.doUnmock("@opentelemetry/sdk-node");
  vi.doUnmock("@opentelemetry/instrumentation-fetch");
  vi.resetModules();
  vi.restoreAllMocks();
  vi.unstubAllEnvs();
});

it("exits the server when its settings do not validate", async () => {
  vi.stubEnv("NEXT_RUNTIME", "nodejs");
  vi.doMock("@/lib/env", () => {
    throw new Error("Invalid environment variables: {}");
  });
  const exit = vi.spyOn(process, "exit").mockImplementation((() => {
    throw new Error("exited");
  }) as never);
  vi.spyOn(console, "error").mockImplementation(() => {});
  const { register } = await import("@/instrumentation");
  await expect(register()).rejects.toThrow("exited");
  expect(exit).toHaveBeenCalledWith(1);
});

it("starts telemetry in the node runtime", async () => {
  vi.stubEnv("NEXT_RUNTIME", "nodejs");
  vi.doMock("@/lib/env", () => ({ env: {} }));
  const start = vi.fn();
  vi.doMock("@opentelemetry/sdk-node", () => ({
    NodeSDK: class {
      start = start;
    },
  }));
  vi.doMock("@opentelemetry/instrumentation-fetch", () => ({ FetchInstrumentation: class {} }));
  const { register } = await import("@/instrumentation");
  await register();
  expect(start).toHaveBeenCalledOnce();
});
