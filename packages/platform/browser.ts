import { through } from "./transport";

/** Where a web relays its member's calls (`relay.ts` is the table of them). */
export const RELAY_BASE = "/api/platform";

/**
 * The client a generated call uses when it names none: the browser's, through the web's relay. On a server it refuses,
 * since every request there shares it and one person's token would go out with another's call.
 */
export const createClientConfig = <T extends object>(config?: T) => ({
  ...(config as T),
  fetch: through(() => {
    if (typeof window === "undefined") throw new Error("a call on the server names its client");
    return RELAY_BASE;
  }),
});
