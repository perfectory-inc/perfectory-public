import { RELAY_BASE } from "@perfectory/platform/browser";
import { type Operation, RELAYED, type RelayedOperation, type Service } from "@perfectory/platform/relay-staff";
import { settings } from "./settings";

/** What this server asks for itself: no screen puts a sign-in on record or asks when a password changed. */
const OWN: readonly Operation[] = ["staffSession", "staffPasswordChangedAt"];

const OPERATIONS = RELAYED.filter(({ operationId }) => !OWN.includes(operationId)).map((operation) => ({
  ...operation,
  pattern: new URLPattern({ pathname: `${RELAY_BASE}${operation.pattern}` }),
}));

/** Where each service is. */
function originOf(service: Service): string {
  const { foundation, edge } = settings();
  // The staff's own services have no public address.
  return ["data-catalog", "lineage-review", "staff-accounts"].includes(service) ? foundation : edge;
}

export interface Asked {
  operation: Pick<RelayedOperation, "operationId" | "signedIn">;
  /** The service's address of it, without the query. */
  address: string;
  /** The values in its path. */
  path: Record<string, string | undefined>;
}

/**
 * What a signed-in browser asks for by `method pathname`, or null for what no screen may. The services decide who may do
 * what; this only narrows what can be asked for at all.
 */
export function askedFor(method: string, pathname: string): Asked | null {
  for (const { pattern, ...operation } of OPERATIONS) {
    const found = operation.method === method && pattern.exec({ pathname });
    if (found)
      return {
        operation,
        // As the pattern read it, so no other operation is reached.
        address: originOf(operation.service) + found.pathname.input.slice(RELAY_BASE.length),
        path: found.pathname.groups,
      };
  }
  return null;
}
