import { PlatformError } from "@perfectory/platform";
import { isHTTPError } from "ky";

/**
 * What a service said when it refused a request: the fields of its problem answer, none when it is not one.
 * ky has already read the answer's body into `error.data`; `error.response` cannot be read again.
 */
export function refusalOf(error: unknown): Readonly<Record<string, unknown>> {
  const data = error instanceof PlatformError ? error.body : isHTTPError(error) ? error.data : null;
  return typeof data === "object" && data !== null ? (data as Record<string, unknown>) : {};
}

/** Why the platform's listing service refused, in the words it says to a person; `fallback` when it was not that. */
export function refusalDetail(error: unknown, fallback: string): string {
  const { code, detail } = refusalOf(error);
  return typeof code === "string" && typeof detail === "string" ? detail : fallback;
}
