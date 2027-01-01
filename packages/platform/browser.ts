import { through } from "./transport";

/** Where a web relays its member's calls (`relay.ts` is the table of them). */
export const RELAY_BASE = "/api/platform";

let ours: Readonly<Record<string, string>> = {};
/** What this web's relay asks of its own pages on every call, such as the session's CSRF value. */
export function callWith(headers: Readonly<Record<string, string>>): void {
  ours = headers;
}

/** The browser's way out: through the web's relay. */
export const ask = through(
  () => {
    if (typeof window === "undefined") throw new Error("a call on the server names its client");
    return RELAY_BASE;
  },
  (address, init) => {
    const headers = new Headers(init?.headers);
    for (const [name, value] of Object.entries(ours)) headers.set(name, value);
    return fetch(address, { ...init, headers });
  },
);

/**
 * The client a generated call uses when it names none: the browser's, through the web's relay. On a server it refuses,
 * since every request there shares it and one person's token would go out with another's call.
 */
export const createClientConfig = <T extends object>(config?: T) => ({
  ...(config as T),
  fetch: ask,
});
