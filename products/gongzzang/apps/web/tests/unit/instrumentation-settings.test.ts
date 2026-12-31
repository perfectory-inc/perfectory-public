// @vitest-environment node

import { afterEach, expect, it, vi } from "vitest";

afterEach(() => {
  vi.doUnmock("@/lib/env");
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

it("logs the number a screen gives for a route that broke, and nothing of what its address held", async () => {
  const log = vi.spyOn(console, "warn").mockImplementation(() => {});
  const { onRequestError } = await import("@/instrumentation");
  const request = {
    path: "/api/auth/callback?code=a-secret",
    method: "GET",
    headers: { "cf-ray": "8f1c2ab-ICN", "x-request-id": "made-up" },
  };
  const context = { routerKind: "App Router", revalidateReason: undefined } as const;
  const routePath = "/api/auth/callback";
  // A page's own number is already in the line Next writes of it.
  await onRequestError(new Error("down"), request, { ...context, routePath, routeType: "render" });
  expect(log).not.toHaveBeenCalled();
  await onRequestError(new Error("down"), request, { ...context, routePath, routeType: "route" });
  expect(log.mock.calls).toEqual([["[route] %s %s broke", "8f1c2ab-ICN", routePath]]);
});
