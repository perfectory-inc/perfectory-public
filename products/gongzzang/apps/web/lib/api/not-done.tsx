import { PlatformError } from "@perfectory/platform";
import { ErrorNumber } from "@perfectory/ui";
import { REQUEST_ID } from "@perfectory/web-session/request-id";
import { isHTTPError } from "ky";
import type { ReactNode } from "react";
import { detailOf, statusOf } from "./refusal";

/** The number our logs have the failed request under; none when no answer came. */
function numberIn(error: unknown): string | undefined {
  if (error instanceof PlatformError) return error.requestId;
  return isHTTPError(error) ? (error.response.headers.get(REQUEST_ID) ?? undefined) : undefined;
}

/**
 * What a person is told of something that was not done: why (`why`), or `fallback` when that is not known. Unless it is
 * theirs to put right, the number to give when they ask us about it stands under it.
 */
export function notDone(error: unknown, fallback: string, why?: string): ReactNode {
  const theirs = why !== undefined && (statusOf(error) ?? 0) < 500;
  const number = theirs ? undefined : numberIn(error);
  return (
    <>
      {why ?? fallback}
      {number && <ErrorNumber number={number} />}
    </>
  );
}

/** {@link notDone} of a request to the platform's listing service, which says why in words for a person. */
export const refusalDetail = (error: unknown, fallback: string): ReactNode =>
  notDone(error, fallback, detailOf(error));
