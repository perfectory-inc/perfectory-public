import { isHTTPError } from "ky";

/**
 * What a service said when it refused a request: the fields of its problem answer, none when it is not one.
 * ky has already read the answer's body into `error.data`; `error.response` cannot be read again.
 */
export function refusalOf(error: unknown): Readonly<Record<string, unknown>> {
  if (!isHTTPError<unknown>(error)) return {};
  const { data } = error;
  return typeof data === "object" && data !== null ? (data as Record<string, unknown>) : {};
}
