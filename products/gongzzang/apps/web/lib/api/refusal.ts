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

function statusOf(error: unknown): number | undefined {
  if (error instanceof PlatformError) return error.status;
  return isHTTPError(error) ? error.response.status : undefined;
}

/** The size limit stands before the service: its answer carries no code of the service's. */
export const isTooLarge = (error: unknown): boolean => statusOf(error) === 413;

/** The service has no such thing: asking again does not help. */
export const isMissing = (error: unknown): boolean => statusOf(error) === 404;

/** The session is over: only signing in again helps, trying again does not. */
export const isSignedOut = (error: unknown): boolean => statusOf(error) === 401;

/** A paper refused for what its own file is: the field `paper` was picked in says why, not the whole form. */
export class PaperRefused extends Error {
  constructor(
    readonly paper: File,
    cause: unknown,
  ) {
    super("a paper was refused", { cause });
  }
}

/**
 * Why the platform's listing service refused, in the words it says to a person; `fallback` when it was not that, or when
 * the service itself failed (`internal`): it then says only that it did, and `fallback` says what to do.
 */
export function refusalDetail(error: unknown, fallback: string): string {
  const { code, detail } = refusalOf(error);
  if (typeof code !== "string" || code === "internal") return fallback;
  return typeof detail === "string" ? detail : fallback;
}
