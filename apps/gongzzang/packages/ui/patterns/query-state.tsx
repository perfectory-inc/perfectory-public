"use client";

import { isHTTPError, isNetworkError } from "ky";
import { useTranslations } from "next-intl";
import type { ReactNode } from "react";
import { cn } from "../lib/utils";
import { Button } from "../primitives/button";

/** One read of the server, as TanStack Query answers it. */
export interface Read<T = unknown> {
  readonly data: T | undefined;
  readonly error: unknown;
  /** It failed with nothing to show. A failed re-read keeps the answer it had. */
  readonly isLoadingError: boolean;
  readonly refetch: () => unknown;
}

interface QueryStateProps<T> {
  readonly read: Read<T>;
  /** What could not be read, as a sentence: "알림을 불러오지 못했어요". */
  readonly failed: string;
  /** What an empty answer says; `null` when `children` draws an empty answer too. */
  readonly empty: ReactNode;
  /** An answer with nothing in it, when it is neither `null` nor an empty list. */
  readonly isEmpty?: (data: NonNullable<T>) => boolean;
  /** The shape of what is coming; words when left out. */
  readonly loading?: ReactNode;
  /** Where waiting, failure and emptiness stand on the screen. */
  readonly className?: string;
  readonly children: (data: NonNullable<T>) => ReactNode;
}

/** A read's four states, one drawing each: waiting, failed (or not allowed), empty, and the answer. */
export function QueryState<T>({
  read,
  failed,
  empty,
  isEmpty = (data) => Array.isArray(data) && data.length === 0,
  loading,
  className,
  children,
}: QueryStateProps<T>): ReactNode {
  const t = useTranslations("queryState");
  if (read.isLoadingError)
    return (
      <LoadFailed what={failed} error={read.error} retry={read.refetch} className={className} />
    );
  if (read.data === undefined) return <Said className={className}>{loading ?? t("loading")}</Said>;
  if (read.data === null || (empty !== null && isEmpty(read.data)))
    return <Said className={className}>{empty}</Said>;
  return children(read.data);
}

function Said({ className, children }: { className?: string | undefined; children: ReactNode }) {
  if (typeof children !== "string") return <div className={className}>{children}</div>;
  return (
    <p role="status" className={cn("text-body-sm text-muted", className)}>
      {children}
    </p>
  );
}

/** What could not be read, why in the reader's words, and the button that asks for it again. */
export function LoadFailed({
  what,
  error,
  retry,
  className,
}: {
  readonly what: string;
  readonly error: unknown;
  readonly retry: () => unknown;
  readonly className?: string | undefined;
}): ReactNode {
  const t = useTranslations("queryState");
  const why = reason(error);
  return (
    <div className={className}>
      <div
        role="alert"
        className="flex flex-wrap items-center justify-between gap-3 rounded-md border border-hairline bg-canvas px-4 py-3 text-body-sm"
      >
        <div>
          <p className="font-semibold text-error">{what}</p>
          <p className="text-muted">{t(why)}</p>
        </div>
        {why !== "forbidden" && why !== "missing" && (
          <Button type="button" variant="secondary" size="sm" onClick={() => void retry()}>
            {t("again")}
          </Button>
        )}
      </div>
    </div>
  );
}

/** The same for reads a screen shows nothing of until they answer: nothing while none of them has failed. */
export function ReadsFailed({
  what,
  reads,
}: {
  readonly what: string;
  readonly reads: readonly Read[];
}): ReactNode {
  const failed = reads.filter((read) => read.isLoadingError);
  if (!failed[0]) return null;
  return (
    <LoadFailed
      what={what}
      error={failed[0].error}
      retry={() => failed.map((read) => read.refetch())}
    />
  );
}

/** Never the server's own words: those are for us, and not in Korean. */
function reason(error: unknown): "network" | "signedOut" | "forbidden" | "missing" | "server" {
  // A `fetch` that never reached the server rejects with a TypeError.
  if (isNetworkError(error) || error instanceof TypeError) return "network";
  if (isHTTPError(error) && error.response.status === 401) return "signedOut";
  if (isHTTPError(error) && error.response.status === 403) return "forbidden";
  if (isHTTPError(error) && error.response.status === 404) return "missing";
  return "server";
}
