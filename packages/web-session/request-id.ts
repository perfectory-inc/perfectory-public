/** The header a request's number goes to a service in and comes back in. */
export const REQUEST_ID = "x-request-id";

/** What a service takes for a number (service-shell `RequestId::of`): any other it would replace with one of its own. */
const NUMBER = /^[\w=-]{1,64}$/;

/**
 * The number the edge in front of this web gave a request, else a new one. `edges` names the headers those edges write
 * over whatever a visitor sent, the nearest first. No other header is read: it would be the visitor's own word.
 */
export function requestIdOf(headers: Headers, edges: readonly string[]): string {
  const given = edges.map((name) => headers.get(name)).find((value) => value !== null) ?? "";
  return NUMBER.test(given) ? given : crypto.randomUUID();
}
