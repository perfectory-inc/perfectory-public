import { type Operation, RELAYED } from "@perfectory/platform/relay-staff";

/** What a person with these roles can do: the staff's operations whose doors let them in. */
export const opened = (roles: readonly string[]): Operation[] =>
  RELAYED.filter((one) => one.signedIn && (one.roles.length === 0 || one.roles.some((role) => roles.includes(role)))).map(
    ({ operationId }) => operationId,
  );
