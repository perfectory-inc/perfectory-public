import type { Instrumentation } from "next";
import { numberOf } from "@/lib/platform/request-number";

export async function register() {
  // Next logs a failed register() as "Failed to prepare server" and keeps serving: a server without its settings
  // exits here instead, naming them.
  if (process.env.NEXT_RUNTIME === "nodejs") {
    await import("./lib/env").catch((error: unknown) => {
      console.error(error);
      process.exit(1);
    });
    (await import("./lib/session/sweep")).keepSwept();
  }
}

/** Next logs the error of a route that broke, but not the number its answer went out with (proxy.ts). */
export const onRequestError: Instrumentation.onRequestError = (_, { headers }, context) => {
  if (context.routeType !== "route") return;
  const number = numberOf(new Headers(headers as Record<string, string>));
  console.warn("[route] %s %s broke", number, context.routePath);
};
