import { createClient, createConfig } from "./generated/member/client";
import { through } from "./transport";

export { RELAY_BASE } from "./browser";
export { PlatformError } from "./transport";

export type PlatformClient = ReturnType<typeof createClient>;

/** A server's client for one request, given to each call as `client`: `send` puts that person's token on it. */
export const clientFor = (origin: string, send: typeof fetch): PlatformClient =>
  createClient(createConfig({ throwOnError: true, fetch: through(() => origin, send) }));
